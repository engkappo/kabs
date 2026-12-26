//! The "Kabs" submenu Explorer shows for right-clicked files and folders.
//!
//! Explorer loads this DLL into its own process, so it does as little as it
//! can: it builds the menu and starts kabs-gui.exe, which does the work. A
//! panic here would take Explorer with it, so none is allowed to get out.

#![cfg(windows)]

mod menu;
// The one file of the core that the menu needs. Depending on the whole crate
// would load every codec into Explorer.
#[path = "../../kabs-core/src/names.rs"]
mod names;
#[cfg(test)]
mod tests;

use std::cell::{Cell, RefCell};
use std::ffi::{c_void, OsString};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicIsize, AtomicUsize, Ordering};

use windows::Win32::Foundation::{
    CLASS_E_CLASSNOTAVAILABLE, CLASS_E_NOAGGREGATION, E_FAIL, E_INVALIDARG, E_NOTIMPL, E_POINTER,
    HINSTANCE, HMODULE, S_FALSE, S_OK,
};
use windows::Win32::Globalization::GetUserDefaultUILanguage;
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, BITMAPINFO,
    BITMAPINFOHEADER, DIB_RGB_COLORS, HBITMAP,
};
use windows::Win32::System::Com::{
    IClassFactory, IClassFactory_Impl, IDataObject, DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL,
};
use windows::Win32::System::LibraryLoader::GetModuleFileNameW;
use windows::Win32::System::Ole::{ReleaseStgMedium, CF_HDROP};
use windows::Win32::System::Registry::HKEY;
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    DragQueryFileW, ExtractIconExW, IContextMenu, IContextMenu_Impl, IShellExtInit,
    IShellExtInit_Impl, CMF_DEFAULTONLY, CMINVOKECOMMANDINFO, HDROP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyIcon, DestroyMenu, DrawIconEx, GetSystemMetrics,
    InsertMenuItemW, DI_NORMAL, HMENU, MENUITEMINFOW, MF_SEPARATOR, MF_STRING, MIIM_BITMAP,
    MIIM_ID, MIIM_STRING, MIIM_SUBMENU, SM_CXSMICON, SM_CYSMICON,
};
use windows_core::{implement, IUnknown, Interface, Ref, BOOL, GUID, HRESULT, PCWSTR, PSTR, PWSTR};

use menu::Item;

/// Also written in installer/kabs.iss.
pub const CLSID: GUID = GUID::from_u128(0xB41AA692_1BDF_4503_90A9_6CBB39DAB603);

/// Objects and server locks still in use; the DLL may go when there are none.
static IN_USE: AtomicUsize = AtomicUsize::new(0);
static MODULE: AtomicIsize = AtomicIsize::new(0);

#[no_mangle]
extern "system" fn DllMain(module: HINSTANCE, reason: u32, _reserved: *mut c_void) -> BOOL {
    const PROCESS_ATTACH: u32 = 1;
    if reason == PROCESS_ATTACH {
        MODULE.store(module.0 as isize, Ordering::Relaxed);
    }
    true.into()
}

/// # Safety
/// Called by COM with valid pointers.
#[no_mangle]
pub unsafe extern "system" fn DllGetClassObject(
    class: *const GUID,
    interface: *const GUID,
    object: *mut *mut c_void,
) -> HRESULT {
    if class.is_null() || interface.is_null() || object.is_null() {
        return E_POINTER;
    }
    unsafe {
        *object = std::ptr::null_mut();
        if *class != CLSID {
            return CLASS_E_CLASSNOTAVAILABLE;
        }
        let factory: IClassFactory = Factory.into();
        factory.query(interface, object)
    }
}

#[no_mangle]
pub extern "system" fn DllCanUnloadNow() -> HRESULT {
    if IN_USE.load(Ordering::SeqCst) == 0 {
        S_OK
    } else {
        S_FALSE
    }
}

#[implement(IClassFactory)]
struct Factory;

impl IClassFactory_Impl for Factory_Impl {
    fn CreateInstance(
        &self,
        outer: Ref<IUnknown>,
        interface: *const GUID,
        object: *mut *mut c_void,
    ) -> windows_core::Result<()> {
        if interface.is_null() || object.is_null() {
            return Err(E_POINTER.into());
        }
        unsafe { *object = std::ptr::null_mut() };
        if !outer.is_null() {
            return Err(CLASS_E_NOAGGREGATION.into());
        }
        let menu: IShellExtInit = Menu::new().into();
        unsafe { menu.query(interface, object).ok() }
    }

    fn LockServer(&self, lock: BOOL) -> windows_core::Result<()> {
        if lock.as_bool() {
            IN_USE.fetch_add(1, Ordering::SeqCst);
        } else {
            IN_USE.fetch_sub(1, Ordering::SeqCst);
        }
        Ok(())
    }
}

/// One right click.
#[implement(IShellExtInit, IContextMenu)]
struct Menu {
    paths: RefCell<Vec<PathBuf>>,
    /// Arguments for kabs-gui, in the order of the menu's command numbers.
    commands: RefCell<Vec<Vec<OsString>>>,
    icon: Cell<HBITMAP>,
}

impl Menu {
    fn new() -> Self {
        IN_USE.fetch_add(1, Ordering::SeqCst);
        Self {
            paths: RefCell::default(),
            commands: RefCell::default(),
            icon: Cell::default(),
        }
    }

    /// Put the "Kabs" item and its submenu at `index`, numbering commands
    /// from `first`. Returns how many numbers were used.
    fn build(&self, parent: HMENU, index: u32, first: u32, last: u32) -> Option<u32> {
        let arabic = arabic();
        let paths = self.paths.borrow();
        let items = menu::items(&paths, arabic);
        let wanted = items
            .iter()
            .filter(|i| matches!(i, Item::Command { .. }))
            .count() as u32;
        // One number more for the "Kabs" item itself.
        if wanted == 0 || first.checked_add(wanted)? > last {
            return None;
        }

        let submenu = unsafe { CreatePopupMenu() }.ok()?;
        let mut commands = Vec::new();
        for item in items {
            let added = match item {
                Item::Separator => unsafe { AppendMenuW(submenu, MF_SEPARATOR, 0, PCWSTR::null()) },
                Item::Command { label, switches } => {
                    let number = first as usize + commands.len();
                    let mut arguments: Vec<OsString> =
                        switches.iter().map(OsString::from).collect();
                    arguments.extend(paths.iter().map(|p| p.as_os_str().to_owned()));
                    commands.push(arguments);
                    let label = wide(&label);
                    unsafe { AppendMenuW(submenu, MF_STRING, number, PCWSTR(label.as_ptr())) }
                }
            };
            if added.is_err() {
                let _ = unsafe { DestroyMenu(submenu) };
                return None;
            }
        }

        let mut title = wide(if arabic { "كبس" } else { "Kabs" });
        let mut entry = MENUITEMINFOW {
            cbSize: size_of::<MENUITEMINFOW>() as u32,
            fMask: MIIM_SUBMENU | MIIM_STRING | MIIM_ID,
            wID: first + wanted,
            hSubMenu: submenu,
            dwTypeData: PWSTR(title.as_mut_ptr()),
            ..Default::default()
        };
        if self.icon.get().is_invalid() {
            if let Some(icon) = program().and_then(|p| small_icon(&p)) {
                self.icon.set(icon);
            }
        }
        if !self.icon.get().is_invalid() {
            entry.fMask |= MIIM_BITMAP;
            entry.hbmpItem = self.icon.get();
        }
        if unsafe { InsertMenuItemW(parent, index, true, &entry) }.is_err() {
            let _ = unsafe { DestroyMenu(submenu) };
            return None;
        }
        *self.commands.borrow_mut() = commands;
        Some(wanted + 1)
    }
}

impl Drop for Menu {
    fn drop(&mut self) {
        let icon = self.icon.get();
        if !icon.is_invalid() {
            let _ = unsafe { DeleteObject(icon.into()) };
        }
        IN_USE.fetch_sub(1, Ordering::SeqCst);
    }
}

impl IShellExtInit_Impl for Menu_Impl {
    fn Initialize(
        &self,
        _folder: *const ITEMIDLIST,
        data: Ref<IDataObject>,
        _class: HKEY,
    ) -> windows_core::Result<()> {
        let data = data.ok()?;
        let paths = catch_unwind(AssertUnwindSafe(|| selected(data)))
            .unwrap_or_else(|_| Err(E_FAIL.into()))?;
        *self.paths.borrow_mut() = paths;
        Ok(())
    }
}

impl IContextMenu_Impl for Menu_Impl {
    fn QueryContextMenu(
        &self,
        menu: HMENU,
        index: u32,
        first: u32,
        last: u32,
        flags: u32,
    ) -> HRESULT {
        // A double click asks only for the default item, which is not ours.
        if flags & CMF_DEFAULTONLY != 0 {
            return S_OK;
        }
        let used = catch_unwind(AssertUnwindSafe(|| self.build(menu, index, first, last)));
        // A success code whose low part says how many numbers were taken.
        HRESULT(used.ok().flatten().unwrap_or(0) as i32)
    }

    fn InvokeCommand(&self, info: *const CMINVOKECOMMANDINFO) -> windows_core::Result<()> {
        let info = unsafe { info.as_ref() }.ok_or(E_POINTER)?;
        // A small number is the position of our item; anything else is a
        // command named by text, which we have none of.
        let verb = info.lpVerb.0 as usize;
        if verb > 0xFFFF {
            return Err(E_FAIL.into());
        }
        let commands = self.commands.borrow();
        let arguments = commands.get(verb).ok_or(E_INVALIDARG)?;
        catch_unwind(AssertUnwindSafe(|| start(arguments)))
            .ok()
            .flatten()
            .ok_or_else(|| E_FAIL.into())
    }

    fn GetCommandString(
        &self,
        _command: usize,
        _kind: u32,
        _reserved: *const u32,
        _name: PSTR,
        _length: u32,
    ) -> windows_core::Result<()> {
        Err(E_NOTIMPL.into())
    }
}

/// The files and folders Explorer has selected.
fn selected(data: &IDataObject) -> windows_core::Result<Vec<PathBuf>> {
    let format = FORMATETC {
        cfFormat: CF_HDROP.0,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    };
    unsafe {
        let mut medium = data.GetData(&format)?;
        let drop = HDROP(medium.u.hGlobal.0);
        let count = DragQueryFileW(drop, u32::MAX, None);
        let paths = (0..count)
            .filter_map(|i| {
                let length = DragQueryFileW(drop, i, None) as usize;
                let mut name = vec![0; length + 1];
                let written = DragQueryFileW(drop, i, Some(&mut name)) as usize;
                (written > 0).then(|| PathBuf::from(OsString::from_wide(&name[..written])))
            })
            .collect();
        ReleaseStgMedium(&mut medium);
        Ok(paths)
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// The language chosen in Kabs, or else the one Windows is shown in.
fn arabic() -> bool {
    let chosen = std::env::var_os("APPDATA")
        .and_then(|d| std::fs::read_to_string(Path::new(&d).join("Kabs").join("language")).ok());
    match chosen.as_deref().map(str::trim) {
        Some(code) if code.starts_with("ar") => true,
        Some(code) if code.starts_with("en") => false,
        // The low ten bits name the language; 1 is Arabic.
        _ => (unsafe { GetUserDefaultUILanguage() } & 0x3FF) == 1,
    }
}

/// kabs-gui.exe, which is installed beside this DLL.
fn program() -> Option<PathBuf> {
    let module = HMODULE(MODULE.load(Ordering::Relaxed) as *mut c_void);
    let mut name = vec![0; 32768];
    let length = unsafe { GetModuleFileNameW(Some(module), &mut name) } as usize;
    let dll = PathBuf::from(OsString::from_wide(name.get(..length)?));
    Some(dll.parent()?.join("kabs-gui.exe"))
}

/// The program's icon as a bitmap with transparency, which menus can show.
fn small_icon(program: &Path) -> Option<HBITMAP> {
    let path: Vec<u16> = program.as_os_str().encode_wide().chain([0]).collect();
    unsafe {
        let mut icon = Default::default();
        if ExtractIconExW(PCWSTR(path.as_ptr()), 0, None, Some(&mut icon), 1) == 0
            || icon.is_invalid()
        {
            return None;
        }
        let (width, height) = (GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON));
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                // Negative: the first row is the top one.
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let bitmap = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0).ok();
        if let Some(bitmap) = bitmap {
            let canvas = CreateCompatibleDC(None);
            let before = SelectObject(canvas, bitmap.into());
            let _ = DrawIconEx(canvas, 0, 0, icon, width, height, 0, None, DI_NORMAL);
            SelectObject(canvas, before);
            let _ = DeleteDC(canvas);
        }
        let _ = DestroyIcon(icon);
        bitmap
    }
}

/// Windows allows a command line of 32767 units, which a large selection can
/// pass; the arguments then travel in a file that kabs-gui deletes.
fn start(arguments: &[OsString]) -> Option<()> {
    let program = program()?;
    let mut command = std::process::Command::new(&program);
    // Not Explorer's folder, which would be held open while Kabs runs.
    command.current_dir(program.parent()?);
    let length: usize = arguments.iter().map(|a| a.encode_wide().count() + 3).sum();
    if length < 30_000 {
        command.args(arguments);
    } else {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?;
        let name = format!("kabs-args-{}-{}.txt", std::process::id(), now.as_nanos());
        let list = std::env::temp_dir().join(name);
        let lines: Vec<String> = arguments
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        std::fs::write(&list, lines.join("\n")).ok()?;
        command.arg("--args-file").arg(list);
    }
    command.spawn().ok().map(drop)
}
