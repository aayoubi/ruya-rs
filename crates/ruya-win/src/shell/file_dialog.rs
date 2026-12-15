//! The Open dialog (C#: `Microsoft.Win32.OpenFileDialog`): `IFileOpenDialog` on a thread of its
//! own, so its modal loop never runs inside GPUI's. The owner is disabled while it is up.

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize,
};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FileOpenDialog, IFileOpenDialog, IShellItem, SHCreateItemFromParsingName, SIGDN_FILESYSPATH,
};
use windows::core::{HSTRING, PCWSTR};

/// Asks for one existing file. `filter`: a name and its patterns, such as `("Image",
/// "*.png;*.jpg")`. `current`: a path to start from (its folder and name), or "". Blocks until the
/// presenter picks or cancels: call off the UI thread, or use [`open_file_async`].
pub fn open_file(owner: Option<HWND>, title: &str, filter: (&str, &str), current: &str) -> windows::core::Result<Option<String>> {
    unsafe {
        let init = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let result = (|| {
            let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
            let (name, spec) = (HSTRING::from(filter.0), HSTRING::from(filter.1));
            dialog.SetFileTypes(&[COMDLG_FILTERSPEC { pszName: PCWSTR(name.as_ptr()), pszSpec: PCWSTR(spec.as_ptr()) }])?;
            dialog.SetOptions(dialog.GetOptions()? | FOS_FILEMUSTEXIST | FOS_FORCEFILESYSTEM)?;
            dialog.SetTitle(&HSTRING::from(title))?;
            if !current.is_empty() {
                let path = std::path::Path::new(current);
                if let Some(dir) = path.parent().filter(|d| d.is_dir())
                    && let Ok(folder) = SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(dir.as_os_str()), None)
                {
                    dialog.SetFolder(&folder)?;
                }
                if let Some(file) = path.file_name() {
                    dialog.SetFileName(&HSTRING::from(file))?;
                }
            }
            if dialog.Show(owner).is_err() {
                return Ok(None); // cancelled
            }
            let item = dialog.GetResult()?;
            let p = item.GetDisplayName(SIGDN_FILESYSPATH)?;
            let s = p.to_string().unwrap_or_default();
            CoTaskMemFree(Some(p.0 as *const _));
            Ok(Some(s))
        })();
        if init.is_ok() {
            CoUninitialize();
        }
        result
    }
}

/// [`open_file`] on a new thread; the answer arrives on the returned channel (None when cancelled
/// or failed).
pub fn open_file_async(owner: Option<HWND>, title: &str, filter: (&str, &str), current: &str) -> async_channel::Receiver<Option<String>> {
    let (tx, rx) = async_channel::bounded(1);
    let owner = owner.map(|h| h.0 as isize);
    let (title, name, spec, current) = (title.to_string(), filter.0.to_string(), filter.1.to_string(), current.to_string());
    std::thread::Builder::new()
        .name("Ruya open dialog".into())
        .spawn(move || {
            let owner = owner.map(|h| HWND(h as *mut _));
            let picked = open_file(owner, &title, (&name, &spec), &current).unwrap_or_else(|e| {
                tracing::error!("open dialog: {e}");
                None
            });
            let _ = tx.try_send(picked);
        })
        .expect("spawn the open dialog thread");
    rx
}
