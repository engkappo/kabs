//! Drive the DLL the way Explorer does: class factory, selection, menu.

use std::path::Path;

use windows::Win32::System::Com::{
    CoInitializeEx, CoTaskMemFree, IClassFactory, IDataObject, COINIT_APARTMENTTHREADED,
};
use windows::Win32::UI::Shell::{
    BHID_DataObject, IContextMenu, IShellExtInit, SHCreateShellItemArrayFromIDLists,
    SHParseDisplayName, CMF_DEFAULTONLY, CMF_NORMAL,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreatePopupMenu, DestroyMenu, GetMenuItemCount, GetMenuStringW, GetSubMenu, HMENU,
    MF_BYPOSITION,
};
use windows_core::{Interface, PCWSTR};

use super::*;

fn data_object(paths: &[&Path]) -> IDataObject {
    let ids: Vec<*const ITEMIDLIST> = paths
        .iter()
        .map(|p| {
            let name = wide(&p.to_string_lossy());
            let mut id = std::ptr::null_mut();
            unsafe { SHParseDisplayName(PCWSTR(name.as_ptr()), None, &mut id, 0, None) }.unwrap();
            id.cast_const()
        })
        .collect();
    let data = unsafe {
        let items = SHCreateShellItemArrayFromIDLists(&ids).unwrap();
        items.BindToHandler(None, &BHID_DataObject).unwrap()
    };
    for id in ids {
        unsafe { CoTaskMemFree(Some(id.cast())) };
    }
    data
}

fn new_menu() -> IShellExtInit {
    let mut object = std::ptr::null_mut();
    unsafe {
        DllGetClassObject(&CLSID, &IClassFactory::IID, &mut object)
            .ok()
            .unwrap();
        let factory = IClassFactory::from_raw(object);
        factory.CreateInstance(None).unwrap()
    }
}

fn text(menu: HMENU, position: i32) -> String {
    let mut buffer = [0; 200];
    let length = unsafe { GetMenuStringW(menu, position as u32, Some(&mut buffer), MF_BYPOSITION) };
    String::from_utf16_lossy(&buffer[..length as usize])
}

#[test]
fn explorer_gets_a_submenu() {
    // SAFETY: the test's thread joins an apartment, as Explorer's has.
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }
        .ok()
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    // The short 8.3 form of a temporary folder would change the names.
    let folder = dir.path().canonicalize().unwrap();
    let folder = Path::new(folder.to_str().unwrap().trim_start_matches(r"\\?\"));
    let archive = folder.join("Editor.zip");
    std::fs::write(&archive, "x").unwrap();

    let extension = new_menu();
    unsafe {
        extension
            .Initialize(None, &data_object(&[&archive]), Some(HKEY::default()))
            .unwrap();
    }
    let context: IContextMenu = extension.cast().unwrap();

    let parent = unsafe { CreatePopupMenu() }.unwrap();
    let none = unsafe { context.QueryContextMenu(parent, 0, 100, 200, CMF_DEFAULTONLY) };
    assert_eq!(none.0, 0);
    let used = unsafe { context.QueryContextMenu(parent, 0, 100, 200, CMF_NORMAL) };
    // Four commands and the item that holds them.
    assert_eq!(used.0, 5);
    assert_eq!(unsafe { GetMenuItemCount(Some(parent)) }, 1);
    assert!(["Kabs", "كبس"].contains(&text(parent, 0).as_str()));

    let submenu = unsafe { GetSubMenu(parent, 0) };
    assert_eq!(unsafe { GetMenuItemCount(Some(submenu)) }, 5);
    let last = text(submenu, 4);
    assert!(last.contains("Editor"), "{last}");

    let _ = unsafe { DestroyMenu(parent) };
    assert_eq!(DllCanUnloadNow(), S_FALSE);
    drop(context);
    drop(extension);
    assert_eq!(DllCanUnloadNow(), S_OK);
}
