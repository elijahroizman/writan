//! Windows shell chooser with an additional Open Folder button.
#[cfg(windows)]
pub mod windows_dialog {
    use std::cell::RefCell;
    use std::rc::Rc;

    use windows::core::{implement, w, Interface, Ref, Result, BOOL, HSTRING, PCWSTR};
    use windows::Win32::Foundation::{ERROR_CANCELLED, HWND};
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER,
        COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
    };
    use windows::Win32::System::SystemServices::SFGAO_FOLDER;
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::Win32::UI::Shell::{
        FileOpenDialog, IFileDialog, IFileDialogControlEvents, IFileDialogControlEvents_Impl,
        IFileDialogCustomize, IFileDialogEvents, IFileDialogEvents_Impl, IFileOpenDialog,
        IShellItem, FDE_OVERWRITE_RESPONSE, FDE_SHAREVIOLATION_RESPONSE, FOS_ALLOWMULTISELECT,
        FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, SIGDN_FILESYSPATH,
    };

    const OPEN_FOLDER: u32 = 1;

    /// Hears the Open Folder button and closes the dialog with the folder.
    #[implement(IFileDialogEvents, IFileDialogControlEvents)]
    struct Events {
        folder: Rc<RefCell<Option<String>>>,
    }

    impl IFileDialogEvents_Impl for Events_Impl {
        fn OnFileOk(&self, _: Ref<IFileDialog>) -> Result<()> {
            Ok(())
        }
        fn OnFolderChanging(&self, _: Ref<IFileDialog>, _: Ref<IShellItem>) -> Result<()> {
            Ok(())
        }
        fn OnFolderChange(&self, _: Ref<IFileDialog>) -> Result<()> {
            Ok(())
        }
        fn OnSelectionChange(&self, _: Ref<IFileDialog>) -> Result<()> {
            Ok(())
        }
        fn OnShareViolation(
            &self,
            _: Ref<IFileDialog>,
            _: Ref<IShellItem>,
        ) -> Result<FDE_SHAREVIOLATION_RESPONSE> {
            Ok(FDE_SHAREVIOLATION_RESPONSE(0))
        }
        fn OnTypeChange(&self, _: Ref<IFileDialog>) -> Result<()> {
            Ok(())
        }
        fn OnOverwrite(
            &self,
            _: Ref<IFileDialog>,
            _: Ref<IShellItem>,
        ) -> Result<FDE_OVERWRITE_RESPONSE> {
            Ok(FDE_OVERWRITE_RESPONSE(0))
        }
    }

    impl IFileDialogControlEvents_Impl for Events_Impl {
        fn OnItemSelected(&self, _: Ref<IFileDialogCustomize>, _: u32, _: u32) -> Result<()> {
            Ok(())
        }
        fn OnButtonClicked(&self, customize: Ref<IFileDialogCustomize>, id: u32) -> Result<()> {
            if id != OPEN_FOLDER {
                return Ok(());
            }
            let dialog: IFileDialog = customize.ok()?.cast()?;
            unsafe {
                // A folder selected in the list, or else the one the dialog is showing.
                let selected = dialog.GetCurrentSelection().ok().filter(|item| {
                    item.GetAttributes(SFGAO_FOLDER)
                        .map(|a| a == SFGAO_FOLDER)
                        .unwrap_or(false)
                });
                let item = match selected {
                    Some(item) => item,
                    None => dialog.GetFolder()?,
                };
                if let Some(path) = path_of(&item) {
                    *self.folder.borrow_mut() = Some(path);
                    dialog.Close(ERROR_CANCELLED.to_hresult())?;
                }
            }
            Ok(())
        }
        fn OnCheckButtonToggled(
            &self,
            _: Ref<IFileDialogCustomize>,
            _: u32,
            _: BOOL,
        ) -> Result<()> {
            Ok(())
        }
        fn OnControlActivating(&self, _: Ref<IFileDialogCustomize>, _: u32) -> Result<()> {
            Ok(())
        }
    }

    unsafe fn path_of(item: &IShellItem) -> Option<String> {
        let name = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = name.to_string().ok();
        CoTaskMemFree(Some(name.0 as _));
        path
    }

    pub fn pick(owner: isize, extensions: &[String]) -> std::result::Result<Vec<String>, String> {
        unsafe {
            // The dialog needs a single-threaded apartment; a pool thread already in another one can't show it.
            let init = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
            if init.is_err() {
                return Err(init.message());
            }
            let result = show(HWND(owner as _), extensions).map_err(|e| e.message());
            CoUninitialize();
            result
        }
    }

    unsafe fn show(owner: HWND, extensions: &[String]) -> Result<Vec<String>> {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        dialog.SetOptions(
            dialog.GetOptions()? | FOS_ALLOWMULTISELECT | FOS_FILEMUSTEXIST | FOS_FORCEFILESYSTEM,
        )?;
        dialog.SetTitle(w!("Open"))?;

        let spec = HSTRING::from(
            extensions
                .iter()
                .map(|e| format!("*.{e}"))
                .collect::<Vec<_>>()
                .join(";"),
        );
        let filters = [
            COMDLG_FILTERSPEC {
                pszName: w!("Documents"),
                pszSpec: PCWSTR(spec.as_ptr()),
            },
            COMDLG_FILTERSPEC {
                pszName: w!("All files"),
                pszSpec: w!("*.*"),
            },
        ];
        dialog.SetFileTypes(&filters)?;

        let customize: IFileDialogCustomize = dialog.cast()?;
        customize.AddPushButton(OPEN_FOLDER, w!("Open Folder"))?;

        let folder = Rc::new(RefCell::new(None));
        let events: IFileDialogEvents = Events {
            folder: folder.clone(),
        }
        .into();
        let cookie = dialog.Advise(&events)?;
        let shown = dialog.Show(Some(owner));
        let _ = dialog.Unadvise(cookie);

        if let Some(path) = folder.borrow_mut().take() {
            return Ok(vec![path]);
        }
        if shown.is_err() {
            // Cancelled (or the dialog failed): nothing to open.
            return Ok(Vec::new());
        }
        let items = dialog.GetResults()?;
        let mut paths = Vec::new();
        for i in 0..items.GetCount()? {
            if let Some(path) = path_of(&items.GetItemAt(i)?) {
                paths.push(path);
            }
        }
        Ok(paths)
    }
}
