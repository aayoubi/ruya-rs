//! What screen readers see of a window, through UI Automation (tests and the self-test).

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};
use windows::Win32::UI::Accessibility::{CUIAutomation, IUIAutomation, TreeScope_Descendants, UIA_ButtonControlTypeId};

/// The names of the buttons in `h`'s accessibility tree, in tree order (an unnamed one is ""). Call
/// it off the window's own thread: UI Automation asks that thread for the tree.
pub fn button_names(h: HWND) -> windows::core::Result<Vec<String>> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let uia: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
        let root = uia.ElementFromHandle(h)?;
        let all = root.FindAll(TreeScope_Descendants, &uia.CreateTrueCondition()?)?;
        let mut names = Vec::new();
        for i in 0..all.Length()? {
            let e = all.GetElement(i)?;
            if e.CurrentControlType()? == UIA_ButtonControlTypeId {
                names.push(e.CurrentName().map(|b| b.to_string()).unwrap_or_default());
            }
        }
        Ok(names)
    }
}
