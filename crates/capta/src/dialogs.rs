//! Windows' own dialogs for opening and saving images, used by the editor. They
//! return when the dialog is closed, on a thread that has joined a COM apartment.

use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;

use capta_editor::language::tr;
use windows::Win32::Foundation::{ERROR_CANCELLED, HWND};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FOS_ALLOWMULTISELECT, FOS_FORCEFILESYSTEM, FileOpenDialog, FileSaveDialog, IFileOpenDialog, IFileSaveDialog,
    IShellItem, SIGDN_FILESYSPATH,
};
use windows::core::{HSTRING, Result, w};

/// Images to open. Empty when the dialog was cancelled.
pub fn open_images(owner: HWND) -> Result<Vec<PathBuf>> {
    // SAFETY: the caller's thread has joined an apartment. The dialog and its
    // results are used only here.
    unsafe {
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
            pszName: tr(w!("Images"), w!("이미지")),
            pszSpec: w!("*.png;*.jpg;*.jpeg"),
        }])?;
        dialog.SetOptions(dialog.GetOptions()? | FOS_ALLOWMULTISELECT | FOS_FORCEFILESYSTEM)?;
        if !confirmed(dialog.Show(Some(owner)))? {
            return Ok(Vec::new());
        }
        let chosen = dialog.GetResults()?;
        (0..chosen.GetCount()?).map(|i| path(&chosen.GetItemAt(i)?)).collect()
    }
}

/// Where to save an image, with a name made from the time.
pub fn save_image(owner: HWND) -> Result<Option<PathBuf>> {
    // SAFETY: as above. GetLocalTime only fills in the returned struct.
    unsafe {
        let dialog: IFileSaveDialog = CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER)?;
        dialog.SetFileTypes(&[
            COMDLG_FILTERSPEC { pszName: tr(w!("PNG image"), w!("PNG 이미지")), pszSpec: w!("*.png") },
            COMDLG_FILTERSPEC { pszName: tr(w!("JPEG image"), w!("JPEG 이미지")), pszSpec: w!("*.jpg;*.jpeg") },
        ])?;
        // Follows the chosen type, and is added to a name without one.
        dialog.SetDefaultExtension(w!("png"))?;
        dialog.SetOptions(dialog.GetOptions()? | FOS_FORCEFILESYSTEM)?;
        let t = GetLocalTime();
        let name = format!(
            "{} {:04}-{:02}-{:02} {:02}{:02}{:02}",
            tr("Capture", "캡처"),
            t.wYear,
            t.wMonth,
            t.wDay,
            t.wHour,
            t.wMinute,
            t.wSecond
        );
        dialog.SetFileName(&HSTRING::from(name))?;
        if !confirmed(dialog.Show(Some(owner)))? {
            return Ok(None);
        }
        path(&dialog.GetResult()?).map(Some)
    }
}

/// Whether the user chose something, as opposed to cancelling.
fn confirmed(shown: Result<()>) -> Result<bool> {
    match shown {
        Ok(()) => Ok(true),
        Err(e) if e.code() == ERROR_CANCELLED.to_hresult() => Ok(false),
        Err(e) => Err(e),
    }
}

fn path(item: &IShellItem) -> Result<PathBuf> {
    // SAFETY: the name is a string that the caller frees, after copying it.
    unsafe {
        let name = item.GetDisplayName(SIGDN_FILESYSPATH)?;
        let path = PathBuf::from(std::ffi::OsString::from_wide(name.as_wide()));
        CoTaskMemFree(Some(name.as_ptr().cast()));
        Ok(path)
    }
}
