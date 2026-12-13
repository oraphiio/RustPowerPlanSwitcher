#![cfg_attr(windows, windows_subsystem = "windows")]

#[derive(Clone)]
struct Plan {
    guid: String,
    name: String,
}

fn find_guid(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    for start in 0..bytes.len().saturating_sub(35) {
        let candidate = &bytes[start..start + 36];
        let valid = candidate.iter().enumerate().all(|(index, byte)| {
            if matches!(index, 8 | 13 | 18 | 23) {
                *byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
        });
        if valid {
            return Some(String::from_utf8_lossy(candidate).to_ascii_lowercase());
        }
    }
    None
}

fn parse_settings(value: &str) -> Result<(String, bool), String> {
    let mut lines = value.lines();
    let guid = lines
        .next()
        .and_then(find_guid)
        .ok_or_else(|| "The saved power plan setting is invalid.".to_string())?;
    let keep_in_tray = lines
        .next()
        .is_some_and(|setting| setting.trim().eq_ignore_ascii_case("keep_in_tray=true"));
    Ok((guid, keep_in_tray))
}

fn parse_plans(output: &str) -> Vec<Plan> {
    output
        .lines()
        .filter_map(|line| {
            let guid = find_guid(line)?;
            let start = line.to_ascii_lowercase().find(&guid)?;
            let suffix = line.get(start + 36..)?.trim().trim_end_matches('*').trim();
            let name = suffix
                .strip_prefix('(')
                .and_then(|value| value.strip_suffix(')'))
                .unwrap_or(suffix)
                .trim();

            Some(Plan {
                guid: guid.clone(),
                name: if name.is_empty() {
                    guid
                } else {
                    name.to_string()
                },
            })
        })
        .collect()
}

#[cfg(windows)]
mod windows_app {
    use super::{find_guid, parse_plans, parse_settings, Plan};
    use std::env;
    use std::ffi::c_void;
    use std::path::PathBuf;
    use std::process::{Command, Output};
    use std::ptr::{null, null_mut};

    use std::os::windows::process::CommandExt;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{UpdateWindow, COLOR_WINDOW, HBRUSH};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Shell::{
        Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
        DispatchMessageW, GetCursorPos, GetMessageW, GetWindowLongPtrW, LoadCursorW, LoadIconW,
        MessageBoxW, PostMessageW, PostQuitMessage, RegisterClassW, SendMessageW,
        SetForegroundWindow, SetWindowLongPtrW, SetWindowTextW, ShowWindow, TrackPopupMenu,
        TranslateMessage, BM_GETCHECK, BM_SETCHECK, BN_CLICKED, BS_AUTOCHECKBOX, BS_PUSHBUTTON,
        CBS_DROPDOWNLIST, CB_ADDSTRING, CB_GETCURSEL, CB_SETCURSEL, CREATESTRUCTW, CS_HREDRAW,
        CS_VREDRAW, CW_USEDEFAULT, GWLP_USERDATA, IDC_ARROW, MB_ICONERROR, MB_OK, MF_CHECKED,
        MF_POPUP, MF_SEPARATOR, MF_STRING, SC_MINIMIZE, SW_HIDE, SW_RESTORE, SW_SHOW, TPM_NONOTIFY,
        TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_APP, WM_CLOSE, WM_COMMAND, WM_CREATE, WM_DESTROY,
        WM_LBUTTONDBLCLK, WM_NCCREATE, WM_RBUTTONUP, WM_SYSCOMMAND, WNDCLASSW, WS_CHILD,
        WS_EX_CLIENTEDGE, WS_OVERLAPPEDWINDOW, WS_TABSTOP, WS_VISIBLE, WS_VSCROLL,
    };

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const COMBO_ID: usize = 1001;
    const APPLY_ID: usize = 1002;
    const STATUS_ID: usize = 1003;
    const TRAY_CHECKBOX_ID: usize = 1004;
    const TRAY_ID: u32 = 1;
    const TRAY_CALLBACK: u32 = WM_APP + 1;
    const TRAY_RESTORE_ID: usize = 2000;
    const TRAY_EXIT_ID: usize = 2001;
    const TRAY_PLAN_ID_START: usize = 2100;

    struct AppState {
        plans: Vec<Plan>,
        startup_plan: String,
        selected_guid: String,
        initial_apply_guid: Option<String>,
        applied_guid: Option<String>,
        keep_in_tray: bool,
        tray_added: bool,
        initial_status: String,
        combo: HWND,
        tray_checkbox: HWND,
        status: HWND,
        instance: windows_sys::Win32::Foundation::HINSTANCE,
        icon: windows_sys::Win32::UI::WindowsAndMessaging::HICON,
    }

    fn wide(value: &str) -> Vec<u16> {
        value.encode_utf16().chain(Some(0)).collect()
    }

    fn command_output(program: &str, args: &[&str]) -> Result<Output, String> {
        Command::new(program)
            .args(args)
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map_err(|error| format!("Could not run {program}: {error}"))
    }

    fn output_error(program: &str, output: &Output) -> String {
        let message = String::from_utf8_lossy(&output.stderr).trim().to_string();
        if message.is_empty() {
            format!("{program} exited with status {}.", output.status)
        } else {
            format!("{program} failed: {message}")
        }
    }

    fn get_active_plan() -> Result<String, String> {
        let output = command_output("powercfg", &["/getactivescheme"])?;
        if !output.status.success() {
            return Err(output_error("powercfg /getactivescheme", &output));
        }

        find_guid(&String::from_utf8_lossy(&output.stdout))
            .ok_or_else(|| "Could not read the active power plan GUID.".to_string())
    }

    fn get_plans() -> Result<Vec<Plan>, String> {
        let output = command_output("powercfg", &["/list"])?;
        if !output.status.success() {
            return Err(output_error("powercfg /list", &output));
        }

        let plans = parse_plans(&String::from_utf8_lossy(&output.stdout));
        if plans.is_empty() {
            Err("No Windows power plans were found.".to_string())
        } else {
            Ok(plans)
        }
    }

    fn set_active_plan(guid: &str) -> Result<(), String> {
        let output = command_output("powercfg", &["/setactive", guid])?;
        if output.status.success() {
            Ok(())
        } else {
            Err(output_error("powercfg /setactive", &output))
        }
    }

    fn settings_file() -> Result<PathBuf, String> {
        let app_data = env::var_os("APPDATA")
            .ok_or_else(|| "The Windows APPDATA folder is not available.".to_string())?;
        Ok(PathBuf::from(app_data)
            .join("PowerPlanSwitch")
            .join("selected-plan.txt"))
    }

    fn load_settings() -> Result<(Option<String>, bool), String> {
        let path = settings_file()?;
        match std::fs::read_to_string(path) {
            Ok(value) => {
                parse_settings(&value).map(|(guid, keep_in_tray)| (Some(guid), keep_in_tray))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok((None, false)),
            Err(error) => Err(format!("Could not read saved power plan: {error}")),
        }
    }

    fn save_settings(guid: &str, keep_in_tray: bool) -> Result<(), String> {
        let path = settings_file()?;
        let parent = path
            .parent()
            .ok_or_else(|| "Could not locate the settings folder.".to_string())?;
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("Could not create settings folder: {error}"))?;
        std::fs::write(
            path,
            format!(
                "{guid}\nkeep_in_tray={}\n",
                if keep_in_tray { "true" } else { "false" }
            ),
        )
        .map_err(|error| format!("Could not save selected power plan: {error}"))
    }

    unsafe fn show_message(text: &str) {
        let text = wide(text);
        let title = wide("Power Plan Switch");
        MessageBoxW(
            null_mut(),
            text.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }

    unsafe fn set_status(state: &AppState, text: &str) {
        if !state.status.is_null() {
            let text = wide(text);
            SetWindowTextW(state.status, text.as_ptr());
        }
    }

    unsafe fn add_tray_icon(state: &mut AppState, window: HWND) -> Result<(), String> {
        if state.tray_added {
            return Ok(());
        }

        let mut data: NOTIFYICONDATAW = std::mem::zeroed();
        data.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        data.hWnd = window;
        data.uID = TRAY_ID;
        data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        data.uCallbackMessage = TRAY_CALLBACK;
        data.hIcon = state.icon;
        let tip = wide("Power Plan Switch");
        let length = tip.len().min(data.szTip.len());
        data.szTip[..length].copy_from_slice(&tip[..length]);

        if Shell_NotifyIconW(NIM_ADD, &data) == 0 {
            return Err("Windows could not add the system tray icon.".to_string());
        }
        state.tray_added = true;
        Ok(())
    }

    unsafe fn remove_tray_icon(state: &mut AppState, window: HWND) {
        if state.tray_added {
            let mut data: NOTIFYICONDATAW = std::mem::zeroed();
            data.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
            data.hWnd = window;
            data.uID = TRAY_ID;
            Shell_NotifyIconW(NIM_DELETE, &data);
            state.tray_added = false;
        }
    }

    unsafe fn restore_window(state: &mut AppState, window: HWND) {
        remove_tray_icon(state, window);
        ShowWindow(window, SW_RESTORE);
        SetForegroundWindow(window);
    }

    unsafe fn apply_selected_plan(state: &mut AppState, plan: &Plan) {
        match set_active_plan(&plan.guid) {
            Ok(()) => {
                state.selected_guid = plan.guid.clone();
                state.applied_guid = if plan.guid == state.startup_plan {
                    None
                } else {
                    Some(plan.guid.clone())
                };
                if !state.combo.is_null() {
                    if let Some(index) = state.plans.iter().position(|item| item.guid == plan.guid)
                    {
                        SendMessageW(state.combo, CB_SETCURSEL, index, 0);
                    }
                }

                let status = match save_settings(&state.selected_guid, state.keep_in_tray) {
                    Ok(()) => format!(
                        "Using {}. Close this window to restore the previous plan.",
                        plan.name
                    ),
                    Err(error) => {
                        format!("Using {}, but could not save settings: {error}", plan.name)
                    }
                };
                set_status(state, &status);
            }
            Err(error) => set_status(state, &format!("Could not apply plan: {error}")),
        }
    }

    unsafe fn show_tray_menu(state: &AppState, window: HWND) {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            show_message("Could not create the system tray menu.");
            return;
        }
        let plans_menu = CreatePopupMenu();
        if plans_menu.is_null() {
            DestroyMenu(menu);
            show_message("Could not create the power plan menu.");
            return;
        }

        let restore = wide("Open Power Plan Switch");
        let change_plan = wide("Power plan");
        let exit = wide("Exit completely");
        AppendMenuW(menu, MF_STRING, TRAY_RESTORE_ID, restore.as_ptr());
        for (index, plan) in state.plans.iter().enumerate() {
            let label = wide(&plan.name);
            let flags = MF_STRING
                | if plan.guid == state.selected_guid {
                    MF_CHECKED
                } else {
                    0
                };
            AppendMenuW(
                plans_menu,
                flags,
                TRAY_PLAN_ID_START + index,
                label.as_ptr(),
            );
        }
        AppendMenuW(menu, MF_POPUP, plans_menu as usize, change_plan.as_ptr());
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
        AppendMenuW(menu, MF_STRING, TRAY_EXIT_ID, exit.as_ptr());

        let mut point: POINT = std::mem::zeroed();
        GetCursorPos(&mut point);
        SetForegroundWindow(window);
        let command = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
            point.x,
            point.y,
            0,
            window,
            null(),
        ) as usize;
        DestroyMenu(menu);

        let state_ptr = GetWindowLongPtrW(window, GWLP_USERDATA) as *mut AppState;
        if command == TRAY_RESTORE_ID {
            if !state_ptr.is_null() {
                restore_window(&mut *state_ptr, window);
            }
        } else if command == TRAY_EXIT_ID {
            DestroyWindow(window);
        } else if command >= TRAY_PLAN_ID_START
            && command - TRAY_PLAN_ID_START < state.plans.len()
            && !state_ptr.is_null()
        {
            let index = command - TRAY_PLAN_ID_START;
            let state = &mut *state_ptr;
            let plan = state.plans[index].clone();
            apply_selected_plan(state, &plan);
        }
        PostMessageW(window, 0, 0, 0);
    }

    unsafe fn create_control(
        parent: HWND,
        instance: windows_sys::Win32::Foundation::HINSTANCE,
        class: &str,
        text: &str,
        style: u32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        id: usize,
        extended_style: u32,
    ) -> HWND {
        let class = wide(class);
        let text = wide(text);
        CreateWindowExW(
            extended_style,
            class.as_ptr(),
            text.as_ptr(),
            style,
            x,
            y,
            width,
            height,
            parent,
            id as *mut c_void,
            instance,
            null(),
        )
    }

    unsafe extern "system" fn window_proc(
        window: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if message == WM_NCCREATE {
            let create = lparam as *const CREATESTRUCTW;
            if !create.is_null() {
                SetWindowLongPtrW(window, GWLP_USERDATA, (*create).lpCreateParams as isize);
            }
        }

        let state_ptr = GetWindowLongPtrW(window, GWLP_USERDATA) as *mut AppState;
        match message {
            WM_CREATE => {
                if state_ptr.is_null() {
                    return -1;
                }
                let state = &mut *state_ptr;
                let child = WS_CHILD | WS_VISIBLE | WS_TABSTOP;
                let label = create_control(
                    window,
                    state.instance,
                    "STATIC",
                    "Power plan:",
                    child,
                    20,
                    18,
                    360,
                    22,
                    0,
                    0,
                );
                state.combo = create_control(
                    window,
                    state.instance,
                    "COMBOBOX",
                    "",
                    child | CBS_DROPDOWNLIST as u32 | WS_VSCROLL,
                    20,
                    42,
                    390,
                    220,
                    COMBO_ID,
                    WS_EX_CLIENTEDGE,
                );
                let apply = create_control(
                    window,
                    state.instance,
                    "BUTTON",
                    "Apply and remember",
                    child | BS_PUSHBUTTON as u32,
                    20,
                    82,
                    160,
                    30,
                    APPLY_ID,
                    0,
                );
                state.tray_checkbox = create_control(
                    window,
                    state.instance,
                    "BUTTON",
                    "Keep in system tray when minimized or closed",
                    child | BS_AUTOCHECKBOX as u32,
                    20,
                    122,
                    390,
                    24,
                    TRAY_CHECKBOX_ID,
                    0,
                );
                state.status = create_control(
                    window,
                    state.instance,
                    "STATIC",
                    "",
                    WS_CHILD | WS_VISIBLE,
                    20,
                    153,
                    390,
                    42,
                    STATUS_ID,
                    0,
                );
                if label.is_null()
                    || state.combo.is_null()
                    || apply.is_null()
                    || state.tray_checkbox.is_null()
                    || state.status.is_null()
                {
                    return -1;
                }
                SendMessageW(
                    state.tray_checkbox,
                    BM_SETCHECK,
                    if state.keep_in_tray { 1 } else { 0 },
                    0,
                );

                for plan in &state.plans {
                    let name = wide(&plan.name);
                    SendMessageW(state.combo, CB_ADDSTRING, 0, name.as_ptr() as isize);
                }
                if let Some(index) = state
                    .plans
                    .iter()
                    .position(|plan| plan.guid == state.selected_guid)
                {
                    SendMessageW(state.combo, CB_SETCURSEL, index, 0);
                }

                if let Some(guid) = state.initial_apply_guid.clone() {
                    if let Err(error) = set_active_plan(&guid) {
                        state.initial_status = format!("Could not apply saved plan: {error}");
                    } else {
                        state.applied_guid = Some(guid.clone());
                        let name = state
                            .plans
                            .iter()
                            .find(|plan| plan.guid == guid)
                            .map(|plan| plan.name.as_str())
                            .unwrap_or(&guid);
                        state.initial_status = format!(
                            "Using {name}. Close this window to restore the previous plan."
                        );
                    }
                }
                set_status(state, &state.initial_status);
                0
            }
            WM_COMMAND => {
                if state_ptr.is_null() {
                    return DefWindowProcW(window, message, wparam, lparam);
                }
                let state = &mut *state_ptr;
                let command_id = wparam & 0xffff;
                let notification = (wparam >> 16) & 0xffff;
                if command_id == APPLY_ID && notification == BN_CLICKED as usize {
                    let index = SendMessageW(state.combo, CB_GETCURSEL, 0, 0);
                    if index < 0 {
                        set_status(state, "Select a power plan first.");
                        return 0;
                    }
                    let Some(plan) = state.plans.get(index as usize).cloned() else {
                        set_status(state, "The selected power plan is unavailable.");
                        return 0;
                    };

                    apply_selected_plan(state, &plan);
                    return 0;
                }
                if command_id == TRAY_CHECKBOX_ID && notification == BN_CLICKED as usize {
                    let enabled = SendMessageW(state.tray_checkbox, BM_GETCHECK, 0, 0) == 1;
                    match save_settings(&state.selected_guid, enabled) {
                        Ok(()) => {
                            state.keep_in_tray = enabled;
                            set_status(
                                state,
                                if enabled {
                                    "Closing or minimizing will keep the app running in the tray."
                                } else {
                                    "Closing the window exits and restores the previous plan."
                                },
                            );
                        }
                        Err(error) => {
                            SendMessageW(
                                state.tray_checkbox,
                                BM_SETCHECK,
                                if state.keep_in_tray { 1 } else { 0 },
                                0,
                            );
                            show_message(&format!("Could not save tray setting: {error}"));
                        }
                    }
                    return 0;
                }
                DefWindowProcW(window, message, wparam, lparam)
            }
            WM_CLOSE => {
                if !state_ptr.is_null() {
                    let state = &mut *state_ptr;
                    if state.keep_in_tray {
                        match add_tray_icon(state, window) {
                            Ok(()) => {
                                ShowWindow(window, SW_HIDE);
                                return 0;
                            }
                            Err(error) => show_message(&error),
                        }
                    }
                }
                DestroyWindow(window);
                0
            }
            WM_SYSCOMMAND if (wparam as u32 & 0xfff0) == SC_MINIMIZE => {
                if !state_ptr.is_null() {
                    let state = &mut *state_ptr;
                    if state.keep_in_tray {
                        match add_tray_icon(state, window) {
                            Ok(()) => {
                                ShowWindow(window, SW_HIDE);
                                return 0;
                            }
                            Err(error) => show_message(&error),
                        }
                    }
                }
                DefWindowProcW(window, message, wparam, lparam)
            }
            TRAY_CALLBACK if wparam == TRAY_ID as usize => {
                if lparam as u32 == WM_LBUTTONDBLCLK {
                    if !state_ptr.is_null() {
                        restore_window(&mut *state_ptr, window);
                    }
                } else if lparam as u32 == WM_RBUTTONUP {
                    if !state_ptr.is_null() {
                        show_tray_menu(&*state_ptr, window);
                    }
                }
                0
            }
            WM_DESTROY => {
                if !state_ptr.is_null() {
                    let state = &mut *state_ptr;
                    remove_tray_icon(state, window);
                    if state.applied_guid.is_some() {
                        if let Err(error) = set_active_plan(&state.startup_plan) {
                            show_message(&format!(
                                "The original power plan could not be restored:\n{error}"
                            ));
                        }
                    }
                }
                PostQuitMessage(0);
                0
            }
            _ => DefWindowProcW(window, message, wparam, lparam),
        }
    }

    fn run_gui() -> Result<(), String> {
        let startup_plan = get_active_plan()?;
        let plans = get_plans()?;
        let mut initial_status =
            "Choose a plan and click Apply. Your choice will be used next time the app opens."
                .to_string();

        let (saved_selection, keep_in_tray) = match load_settings() {
            Ok(settings) => settings,
            Err(error) => {
                initial_status = format!("Could not load saved selection: {error}");
                (None, false)
            }
        };
        let saved_plan = saved_selection
            .as_ref()
            .filter(|guid| plans.iter().any(|plan| &plan.guid == *guid));
        if saved_selection.is_some() && saved_plan.is_none() {
            initial_status =
                "The saved power plan is unavailable. Choose another plan and apply it."
                    .to_string();
        }
        let selected_guid = saved_plan
            .map(|guid| guid.clone())
            .or_else(|| {
                plans
                    .iter()
                    .find(|plan| plan.guid == startup_plan)
                    .map(|plan| plan.guid.clone())
            })
            .unwrap_or_else(|| plans[0].guid.clone());
        let initial_apply_guid = saved_plan
            .filter(|guid| guid.as_str() != startup_plan.as_str())
            .cloned();
        if saved_plan.is_some() && initial_apply_guid.is_none() {
            initial_status = "Your remembered power plan is already active.".to_string();
        }

        let instance = unsafe { GetModuleHandleW(null()) };
        if instance.is_null() {
            return Err("Could not get the application instance.".to_string());
        }

        let class_name = wide("PowerPlanSwitchWindow");
        let window_title = wide("Power Plan Switch");
        let icon = unsafe { LoadIconW(instance, 1 as *const u16) };
        if icon.is_null() {
            return Err("Could not load the application icon resource.".to_string());
        }
        let mut state = Box::new(AppState {
            plans,
            startup_plan,
            selected_guid,
            initial_apply_guid,
            applied_guid: None,
            keep_in_tray,
            tray_added: false,
            initial_status: std::mem::take(&mut initial_status),
            combo: null_mut(),
            tray_checkbox: null_mut(),
            status: null_mut(),
            instance,
            icon,
        });
        let window_class = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(window_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: instance,
            hIcon: icon,
            hCursor: unsafe { LoadCursorW(null_mut(), IDC_ARROW) },
            hbrBackground: (COLOR_WINDOW + 1) as HBRUSH,
            lpszMenuName: null(),
            lpszClassName: class_name.as_ptr(),
        };
        if unsafe { RegisterClassW(&window_class) } == 0 {
            return Err("Could not register the application window.".to_string());
        }

        let window = unsafe {
            CreateWindowExW(
                0,
                class_name.as_ptr(),
                window_title.as_ptr(),
                WS_OVERLAPPEDWINDOW,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                450,
                265,
                null_mut(),
                null_mut(),
                instance,
                (&mut *state as *mut AppState).cast(),
            )
        };
        if window.is_null() {
            if state.applied_guid.is_some() {
                if let Err(error) = set_active_plan(&state.startup_plan) {
                    return Err(format!(
                        "Could not create the application window, and could not restore the \
                         original power plan: {error}"
                    ));
                }
            }
            return Err("Could not create the application window.".to_string());
        }

        unsafe {
            ShowWindow(window, SW_SHOW);
            UpdateWindow(window);
        }

        let mut message = unsafe { std::mem::zeroed() };
        loop {
            let result = unsafe { GetMessageW(&mut message, null_mut(), 0, 0) };
            if result == 0 {
                break;
            }
            if result == -1 {
                unsafe {
                    DestroyWindow(window);
                }
                return Err("The Windows message loop failed.".to_string());
            }
            unsafe {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        Ok(())
    }

    pub fn run() {
        if let Err(error) = run_gui() {
            unsafe { show_message(&error) };
        }
    }
}

#[cfg(windows)]
fn main() {
    windows_app::run();
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Power Plan Switch is a Windows-only application.");
}

#[cfg(test)]
mod tests {
    use super::{find_guid, parse_plans, parse_settings};

    #[test]
    fn finds_power_plan_guid() {
        assert_eq!(
            find_guid("Power Scheme GUID: 381b4222-f694-41f0-9685-ff5bb260df2e"),
            Some("381b4222-f694-41f0-9685-ff5bb260df2e".to_string())
        );
    }

    #[test]
    fn parses_power_plans_from_powercfg_output() {
        let output = "Power Scheme GUID: 381b4222-f694-41f0-9685-ff5bb260df2e  (Balanced) *\n\
                      Power Scheme GUID: 8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c  (High performance)";
        let plans = parse_plans(output);
        assert_eq!(plans.len(), 2);
        assert_eq!(plans[0].guid, "381b4222-f694-41f0-9685-ff5bb260df2e");
        assert_eq!(plans[0].name, "Balanced");
        assert_eq!(plans[1].guid, "8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c");
        assert_eq!(plans[1].name, "High performance");
    }

    #[test]
    fn reads_tray_preference_and_accepts_legacy_plan_setting() {
        let guid = "381b4222-f694-41f0-9685-ff5bb260df2e";
        assert_eq!(
            parse_settings(&format!("{guid}\nkeep_in_tray=true\n")).unwrap(),
            (guid.to_string(), true)
        );
        assert_eq!(parse_settings(guid).unwrap(), (guid.to_string(), false));
    }
}
