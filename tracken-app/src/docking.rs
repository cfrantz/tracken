//! Docking APIs missing from imgui-rs 0.12: `DockSpace` and the `DockBuilder`
//! functions, wrapped from `imgui::sys` (which must be built with the
//! `docking` cargo feature so the cimgui docking branch is compiled in).

use bitflags::bitflags;
use imgui::sys;
use imgui::{Condition, Direction, Id};
use sys::ImGuiID;

// `imgui::Id`'s inner u32 is pub(crate); the transmutes below rely on it
// staying a bare u32 newtype.
const _: () = assert!(std::mem::size_of::<Id>() == std::mem::size_of::<ImGuiID>());

fn raw(id: Id) -> ImGuiID {
    unsafe { std::mem::transmute(id) }
}

fn cooked(id: ImGuiID) -> Id {
    unsafe { std::mem::transmute(id) }
}

bitflags! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct DockNodeFlags: u32 {
        const NONE = sys::ImGuiDockNodeFlags_None as u32;
        const KEEP_ALIVE_ONLY = sys::ImGuiDockNodeFlags_KeepAliveOnly as u32;
        const NO_DOCKING_IN_CENTRAL_NODE = sys::ImGuiDockNodeFlags_NoDockingInCentralNode as u32;
        const PASS_THRU_CENTRAL_NODE = sys::ImGuiDockNodeFlags_PassthruCentralNode as u32;
        const NO_SPLIT = sys::ImGuiDockNodeFlags_NoSplit as u32;
        const NO_RESIZE = sys::ImGuiDockNodeFlags_NoResize as u32;
        const AUTO_HIDE_TAB_BAR = sys::ImGuiDockNodeFlags_AutoHideTabBar as u32;

        // Internal (ImGuiDockNodeFlagsPrivate_) values; not exported by cimgui's
        // public enum, verified against the vendored
        // imgui-sys-0.12.0/third-party/imgui-docking/imgui/imgui_internal.h:1582.
        const DOCK_SPACE = 1 << 10;
        const CENTRAL_NODE = 1 << 11;
        const NO_TAB_BAR = 1 << 12;
        const HIDDEN_TAB_BAR = 1 << 13;
        const NO_WINDOW_MENU_BUTTON = 1 << 14;
        const NO_CLOSE_BUTTON = 1 << 15;
        const NO_DOCKING = 1 << 16;
    }
}

pub struct Dock;

impl Dock {
    pub fn dock_space(&self, id: Id, size: [f32; 2], flags: DockNodeFlags) {
        unsafe {
            sys::igDockSpace(raw(id), size.into(), flags.bits() as i32, std::ptr::null());
        }
    }

    #[allow(dead_code)]
    pub fn set_next_window_dock_id(&self, id: Id, cond: Condition) {
        unsafe {
            sys::igSetNextWindowDockID(raw(id), cond as i32);
        }
    }

    #[allow(dead_code)]
    pub fn get_window_dock_id(&self) -> Id {
        unsafe { cooked(sys::igGetWindowDockID()) }
    }

    #[allow(dead_code)]
    pub fn is_window_docked(&self) -> bool {
        unsafe { sys::igIsWindowDocked() }
    }

    pub fn dock_builder_has_node(&self, id: Id) -> bool {
        unsafe { !sys::igDockBuilderGetNode(raw(id)).is_null() }
    }

    pub fn dock_builder_remove_node(&self, id: Id) {
        unsafe {
            sys::igDockBuilderRemoveNode(raw(id));
        }
    }

    pub fn dock_builder_add_node(&self, id: Id, flags: DockNodeFlags) {
        unsafe {
            sys::igDockBuilderAddNode(raw(id), flags.bits() as i32);
        }
    }

    pub fn dock_builder_set_node_size(&self, id: Id, size: [f32; 2]) {
        unsafe {
            sys::igDockBuilderSetNodeSize(raw(id), size.into());
        }
    }

    /// Split `id`, returning `(node_at_dir, node_at_opposite_dir)`.
    pub fn dock_builder_split_node(
        &self,
        id: Id,
        split_dir: Direction,
        split_ratio: f32,
    ) -> (Id, Id) {
        unsafe {
            let mut opposite: ImGuiID = 0;
            let at_dir = sys::igDockBuilderSplitNode(
                raw(id),
                split_dir as i32,
                split_ratio,
                std::ptr::null_mut(),
                &mut opposite,
            );
            (cooked(at_dir), cooked(opposite))
        }
    }

    pub fn dock_builder_dock_window(&self, window_name: &str, id: Id) {
        unsafe {
            let window_name = std::ffi::CString::new(window_name).expect("CString::new");
            sys::igDockBuilderDockWindow(window_name.as_ptr(), raw(id));
        }
    }

    pub fn dock_builder_finish(&self, id: Id) {
        unsafe {
            sys::igDockBuilderFinish(raw(id));
        }
    }
}

/// The main viewport's work area (position, size) — the OS window minus the
/// main menu bar; where a fullscreen dockspace host should sit.
pub fn main_viewport_work_rect() -> ([f32; 2], [f32; 2]) {
    unsafe {
        let vp = sys::igGetMainViewport();
        ([(*vp).WorkPos.x, (*vp).WorkPos.y], [(*vp).WorkSize.x, (*vp).WorkSize.y])
    }
}

/// `TabItemButton` (a tab that behaves like a button, e.g. a trailing '+'),
/// missing from imgui-rs 0.12.
#[allow(dead_code)] // used by the fragment tab bar (Phase C)
pub fn tab_item_button(label: &str, flags: imgui::TabItemFlags) -> bool {
    let label = std::ffi::CString::new(label).expect("CString::new");
    unsafe { sys::igTabItemButton(label.as_ptr(), flags.bits() as i32) }
}
