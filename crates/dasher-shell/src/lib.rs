//! Gezgin'de klasöre sağ tıklayınca ilk menüde görünen "Dasher'a ekle" komutu.
//! Ayar dosyasına kendisi yazmaz; yanındaki `dasher.exe --add` çağrılır.

use std::ffi::{c_void, OsString};
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicPtr, AtomicUsize, Ordering};
use windows::core::{implement, Error, Interface, Ref, Result, BOOL, GUID, HRESULT, IUnknown, PWSTR};
use windows::Win32::Foundation::{
    CLASS_E_CLASSNOTAVAILABLE, CLASS_E_NOAGGREGATION, E_FAIL, E_NOTIMPL, E_POINTER, HINSTANCE, HMODULE,
    S_FALSE, S_OK,
};
use windows::Win32::System::Com::{CoTaskMemFree, IBindCtx, IClassFactory, IClassFactory_Impl};
use windows::Win32::System::LibraryLoader::GetModuleFileNameW;
use windows::Win32::System::SystemServices::DLL_PROCESS_ATTACH;
use windows::Win32::UI::Shell::{
    IEnumExplorerCommand, IExplorerCommand, IExplorerCommand_Impl, IShellItemArray, SHStrDupW, ECF_DEFAULT,
    ECS_ENABLED, SIGDN_FILESYSPATH,
};

/// `package/AppxManifest.xml` içindeki sınıf kimliğiyle aynı olmalı.
pub const CLSID: GUID = GUID::from_u128(0x7B0E2C41_5D8A_4F3B_9C16_2A94D1E7B630);

static MODULE: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
/// Yaşayan COM nesnesi sayısı; sıfırken DLL boşaltılabilir.
static OBJECTS: AtomicUsize = AtomicUsize::new(0);

struct Alive;

impl Alive {
    fn new() -> Alive {
        OBJECTS.fetch_add(1, Ordering::SeqCst);
        Alive
    }
}

impl Drop for Alive {
    fn drop(&mut self) {
        OBJECTS.fetch_sub(1, Ordering::SeqCst);
    }
}

/// DLL'in yanındaki `dasher.exe`.
fn executable() -> Result<PathBuf> {
    let mut buffer = [0u16; 1024];
    let module = HMODULE(MODULE.load(Ordering::SeqCst));
    let length = unsafe { GetModuleFileNameW(Some(module), &mut buffer) } as usize;
    if length == 0 || length >= buffer.len() {
        return Err(Error::from_win32());
    }
    let dll = PathBuf::from(OsString::from_wide(&buffer[..length]));
    Ok(dll.with_file_name("dasher.exe"))
}

/// Seçili tüm klasörler tek çağrıda gönderilir.
fn add_arguments(items: &IShellItemArray) -> Result<Vec<OsString>> {
    let mut arguments = vec![OsString::from("--add")];
    unsafe {
        for index in 0..items.GetCount()? {
            let name = items.GetItemAt(index)?.GetDisplayName(SIGDN_FILESYSPATH)?;
            arguments.push(OsString::from_wide(name.as_wide()));
            CoTaskMemFree(Some(name.0 as *const _));
        }
    }
    Ok(arguments)
}

/// Kabuk, dönen dizgiyi `CoTaskMemFree` ile bırakır.
fn shell_string(text: &str) -> Result<PWSTR> {
    unsafe { SHStrDupW(&windows::core::HSTRING::from(text)) }
}

#[implement(IExplorerCommand)]
struct AddCommand {
    _alive: Alive,
}

impl IExplorerCommand_Impl for AddCommand_Impl {
    fn GetTitle(&self, _items: Ref<'_, IShellItemArray>) -> Result<PWSTR> {
        shell_string("Dasher'a ekle")
    }

    fn GetIcon(&self, _items: Ref<'_, IShellItemArray>) -> Result<PWSTR> {
        shell_string(&format!("{},0", executable()?.display()))
    }

    fn GetToolTip(&self, _items: Ref<'_, IShellItemArray>) -> Result<PWSTR> {
        Err(E_NOTIMPL.into())
    }

    fn GetCanonicalName(&self) -> Result<GUID> {
        Ok(CLSID)
    }

    fn GetState(&self, _items: Ref<'_, IShellItemArray>, _slow: BOOL) -> Result<u32> {
        Ok(ECS_ENABLED.0 as u32)
    }

    fn Invoke(&self, items: Ref<'_, IShellItemArray>, _context: Ref<'_, IBindCtx>) -> Result<()> {
        let arguments = add_arguments(items.ok()?)?;
        std::process::Command::new(executable()?)
            .args(arguments)
            .spawn()
            .map(drop)
            .map_err(|_| E_FAIL.into())
    }

    fn GetFlags(&self) -> Result<u32> {
        Ok(ECF_DEFAULT.0 as u32)
    }

    fn EnumSubCommands(&self) -> Result<IEnumExplorerCommand> {
        Err(E_NOTIMPL.into())
    }
}

#[implement(IClassFactory)]
struct Factory {
    _alive: Alive,
}

impl IClassFactory_Impl for Factory_Impl {
    fn CreateInstance(
        &self,
        outer: Ref<'_, IUnknown>,
        interface: *const GUID,
        object: *mut *mut c_void,
    ) -> Result<()> {
        if interface.is_null() || object.is_null() {
            return Err(E_POINTER.into());
        }
        unsafe { *object = std::ptr::null_mut() };
        if outer.is_some() {
            return Err(CLASS_E_NOAGGREGATION.into());
        }
        let command: IExplorerCommand = AddCommand { _alive: Alive::new() }.into();
        unsafe { command.query(interface, object).ok() }
    }

    fn LockServer(&self, lock: BOOL) -> Result<()> {
        if lock.as_bool() {
            OBJECTS.fetch_add(1, Ordering::SeqCst);
        } else {
            OBJECTS.fetch_sub(1, Ordering::SeqCst);
        }
        Ok(())
    }
}

#[no_mangle]
extern "system" fn DllMain(module: HINSTANCE, reason: u32, _reserved: *mut c_void) -> BOOL {
    if reason == DLL_PROCESS_ATTACH {
        MODULE.store(module.0, Ordering::SeqCst);
    }
    true.into()
}

/// # Safety
/// COM tarafından geçerli işaretçilerle çağrılır.
#[no_mangle]
pub unsafe extern "system" fn DllGetClassObject(
    class: *const GUID,
    interface: *const GUID,
    object: *mut *mut c_void,
) -> HRESULT {
    if class.is_null() || interface.is_null() || object.is_null() {
        return E_POINTER;
    }
    *object = std::ptr::null_mut();
    if *class != CLSID {
        return CLASS_E_CLASSNOTAVAILABLE;
    }
    let factory: IClassFactory = Factory { _alive: Alive::new() }.into();
    factory.query(interface, object)
}

#[no_mangle]
pub extern "system" fn DllCanUnloadNow() -> HRESULT {
    if OBJECTS.load(Ordering::SeqCst) == 0 {
        S_OK
    } else {
        S_FALSE
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::core::{Interface, HSTRING};
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
    use windows::Win32::UI::Shell::{SHCreateItemFromParsingName, SHCreateShellItemArrayFromShellItem, IShellItem};

    fn command() -> IExplorerCommand {
        let mut factory = std::ptr::null_mut();
        unsafe {
            DllGetClassObject(&CLSID, &IClassFactory::IID, &mut factory).ok().unwrap();
            let factory = IClassFactory::from_raw(factory);
            factory.CreateInstance(None).unwrap()
        }
    }

    fn take(text: PWSTR) -> String {
        unsafe {
            let owned = text.to_string().unwrap();
            CoTaskMemFree(Some(text.0 as *const _));
            owned
        }
    }

    #[test]
    fn menu_entry_is_titled_and_enabled() {
        let command = command();
        unsafe {
            assert_eq!(take(command.GetTitle(None).unwrap()), "Dasher'a ekle");
            assert!(take(command.GetIcon(None).unwrap()).ends_with(r"\dasher.exe,0"));
            assert_eq!(command.GetState(None, false).unwrap(), ECS_ENABLED.0 as u32);
            assert_eq!(command.GetFlags().unwrap(), ECF_DEFAULT.0 as u32);
        }
    }

    #[test]
    fn unknown_class_is_rejected() {
        let mut factory = std::ptr::null_mut();
        let result = unsafe { DllGetClassObject(&GUID::zeroed(), &IClassFactory::IID, &mut factory) };
        assert_eq!(result, CLASS_E_CLASSNOTAVAILABLE);
        assert!(factory.is_null());
    }

    #[test]
    fn selected_folder_becomes_add_arguments() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("Masaüstü & Test AI");
        std::fs::create_dir(&folder).unwrap();
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let item: IShellItem =
                SHCreateItemFromParsingName(&HSTRING::from(folder.as_os_str()), None).unwrap();
            let items: IShellItemArray = SHCreateShellItemArrayFromShellItem(&item).unwrap();
            assert_eq!(add_arguments(&items).unwrap(), vec![OsString::from("--add"), folder.into_os_string()]);
        }
    }
}
