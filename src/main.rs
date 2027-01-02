use std::cell::{Cell, RefCell};
use std::io::ErrorKind;
use std::net::{Ipv4Addr, TcpStream};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::Security::Authorization::*;
use windows::Win32::Security::Isolation::*;
use windows::Win32::Security::*;
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::JobObjects::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Input::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::Win32::System::Com::*;
use windows::core::*;

thread_local! { static SEEN: RefCell<Vec<String>> = RefCell::default(); static RENDERS: Cell<u32> = Cell::new(0); }
const MAGIC: usize = 0x52594d;

extern "system" fn proc(w: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT { unsafe {
    match m {
        WM_INPUT => {
            let mut raw = RAWINPUT::default(); let mut size = size_of::<RAWINPUT>() as u32;
            GetRawInputData(HRAWINPUT(lp.0 as _), RID_INPUT, Some((&raw mut raw).cast()), &mut size, size_of::<RAWINPUTHEADER>() as u32);
            if raw.header.dwType == RIM_TYPEKEYBOARD.0 { let k = raw.data.keyboard;
                SEEN.with_borrow_mut(|s| s.push(format!("key make={:#x} flags={} vk={:#x} extra={:#x} device={:?}", k.MakeCode, k.Flags, k.VKey, k.ExtraInformation, raw.header.hDevice.0)));
            } else { let d = raw.data.mouse; SEEN.with_borrow_mut(|s| s.push(format!("mouse buttons={:#x} extra={:#x}", d.Anonymous.Anonymous.usButtonFlags, d.ulExtraInformation))); }
            DefWindowProcW(w, m, wp, lp)
        }
        WM_RENDERFORMAT => {
            let by = GetOpenClipboardWindow().unwrap_or_default(); let mut pid = 0; GetWindowThreadProcessId(by, Some(&mut pid));
            RENDERS.set(RENDERS.get() + 1); println!("  render format {} for window {:?} pid {pid}", wp.0, by.0); put(wp.0 as u32, "from the probe"); LRESULT(0)
        }
        _ => DefWindowProcW(w, m, wp, lp),
    } } }

unsafe fn put(format: u32, text: &str) { unsafe {
    let wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
    let mem = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2).unwrap(); let p = GlobalLock(mem) as *mut u16;
    p.copy_from_nonoverlapping(wide.as_ptr(), wide.len()); let _ = GlobalUnlock(mem);
    println!("  put: {:?}", SetClipboardData(format, Some(HANDLE(mem.0))).is_ok()); } }

fn pump(time: Duration) { let end = Instant::now() + time; unsafe { let mut m = MSG::default(); while Instant::now() < end { while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() { let _ = TranslateMessage(&m); DispatchMessageW(&m); } std::thread::sleep(Duration::from_millis(2)); } } }
fn send(scan: u16, vk: u16, flags: KEYBD_EVENT_FLAGS) { let i = INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(vk), wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: MAGIC } } }; println!("  sent {}", unsafe { SendInput(&[i], size_of::<INPUT>() as i32) }); }
fn title(w: HWND) -> String { let mut b = [0u16; 200]; let n = unsafe { GetWindowTextW(w, &mut b) }; String::from_utf16_lossy(&b[..n as usize]) }

fn container() { unsafe {
    let mut token = HANDLE::default(); OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).unwrap();
    let (mut inside, mut n) = (0u32, 0); GetTokenInformation(token, TokenIsAppContainer, Some((&raw mut inside).cast()), 4, &mut n).unwrap();
    let arg = std::env::args().nth(2).unwrap_or_default();
    if inside != 0 {
        println!("  inside: connect {:?}", TcpStream::connect((Ipv4Addr::LOCALHOST, 9)).map_err(|e| (e.kind(), e.raw_os_error())));
        println!("  inside: connect out {:?}", TcpStream::connect_timeout(&"1.1.1.1:443".parse().unwrap(), Duration::from_secs(5)).map(|_| ()).map_err(|e| (e.kind(), e.raw_os_error())));
        println!("  inside: read granted {:?}", std::fs::read(&arg).map(|b| b.len()).map_err(|e| e.kind()));
        println!("  inside: read other {:?}", std::fs::read(arg.replace("granted", "other")).map(|b| b.len()).map_err(|e| e.kind()));
        println!("  inside: write granted {:?}", std::fs::write(&arg, "x").map_err(|e| e.kind()));
        println!("  inside: write temp {:?} {:?}", std::env::temp_dir(), std::fs::write(std::env::temp_dir().join("rym-x"), "x").map_err(|e| e.kind()));
        println!("  inside: other program {:?}", std::process::Command::new("C:\\Windows\\System32\\whoami.exe").status().map_err(|e| (e.kind(), e.raw_os_error())));
        let mut line = String::new(); std::io::stdin().read_line(&mut line).unwrap(); println!("  inside: stdin {line:?}, thread {:?}", std::thread::spawn(|| 5).join());
        return;
    }
    let name = w!("rym.probe");
    let sid = CreateAppContainerProfile(name, name, name, None).or_else(|e| { println!("  profile {e}"); DeriveAppContainerSidFromAppContainerName(name) }).unwrap();
    // read access for the container on one file, and on this program
    for path in [arg.clone(), std::env::current_exe().unwrap().display().to_string()] {
        let wide = HSTRING::from(path); let mut dacl = std::ptr::null_mut(); let mut sd = PSECURITY_DESCRIPTOR::default();
        GetNamedSecurityInfoW(&wide, SE_FILE_OBJECT, DACL_SECURITY_INFORMATION, None, None, Some(&mut dacl), None, &mut sd).ok().unwrap();
        let ea = EXPLICIT_ACCESS_W { grfAccessPermissions: 0x120089 | 0x20, grfAccessMode: GRANT_ACCESS, grfInheritance: NO_INHERITANCE, Trustee: TRUSTEE_W { TrusteeForm: TRUSTEE_IS_SID, ptstrName: PWSTR(sid.0 as _), ..Default::default() } };
        let mut new = std::ptr::null_mut(); SetEntriesInAclW(Some(&[ea]), Some(dacl), &mut new).ok().unwrap();
        println!("  grant {:?}", SetNamedSecurityInfoW(&wide, SE_FILE_OBJECT, DACL_SECURITY_INFORMATION, None, None, Some(new), None));
    }
    let job = CreateJobObjectW(None, None).unwrap(); let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_ACTIVE_PROCESS; info.BasicLimitInformation.ActiveProcessLimit = 1;
    SetInformationJobObject(job, JobObjectExtendedLimitInformation, (&raw const info).cast(), size_of_val(&info) as u32).unwrap();
    let caps = SECURITY_CAPABILITIES { AppContainerSid: sid, ..Default::default() };
    let mut size = 0; let _ = InitializeProcThreadAttributeList(None, 2, None, &mut size); let mut buf = vec![0u8; size]; let list = LPPROC_THREAD_ATTRIBUTE_LIST(buf.as_mut_ptr().cast());
    InitializeProcThreadAttributeList(Some(list), 2, None, &mut size).unwrap();
    UpdateProcThreadAttribute(list, 0, PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES as usize, Some((&raw const caps).cast()), size_of_val(&caps), None, None).unwrap();
    UpdateProcThreadAttribute(list, 0, 0x2000D, Some((&raw const job).cast()), size_of_val(&job), None, None).unwrap();
    use windows::Win32::System::Console::*;
    let std = [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE].map(|h| GetStdHandle(h).unwrap());
    for h in std { let _ = SetHandleInformation(h, HANDLE_FLAG_INHERIT.0, HANDLE_FLAG_INHERIT); }
    let mut si = STARTUPINFOEXW::default(); si.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32; si.lpAttributeList = list; si.StartupInfo.dwFlags = STARTF_USESTDHANDLES; si.StartupInfo.hStdInput = std[0]; si.StartupInfo.hStdOutput = std[1]; si.StartupInfo.hStdError = std[2];
    let mut cmd: Vec<u16> = format!("\"{}\" container \"{arg}\"\0", std::env::current_exe().unwrap().display()).encode_utf16().collect(); let mut pi = PROCESS_INFORMATION::default();
    let t = Instant::now();
    let r = CreateProcessW(None, Some(PWSTR(cmd.as_mut_ptr())), None, None, true, EXTENDED_STARTUPINFO_PRESENT | CREATE_NO_WINDOW, None, None, &si.StartupInfo, &mut pi);
    println!("  create {r:?}"); if r.is_err() { return; }
    WaitForSingleObject(pi.hProcess, 60_000); let mut code = 0; GetExitCodeProcess(pi.hProcess, &mut code).unwrap(); println!("  exit {code:#x} after {:?}", t.elapsed());
} }

fn main() { unsafe {
    let what = std::env::args().nth(1).unwrap_or_default();
    if what == "container" { return container(); }
    if what == "parent" {
        // The app hides the console and clears the environment.
        let t0 = Instant::now(); let out = std::process::Command::new(std::env::current_exe().unwrap()).env_clear().envs(["SystemRoot","LOCALAPPDATA"].iter().filter_map(|n| Some((n, std::env::var_os(n)?)))).arg("container").arg(std::env::args().nth(2).unwrap()).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).spawn().map(|mut c| { use std::io::Write; c.stdin.take().unwrap().write_all(b"hello\n").unwrap(); c.wait_with_output().unwrap() }).unwrap();
        println!("all {:?}", t0.elapsed()); println!("{} {}", out.status, String::from_utf8_lossy(&out.stdout)); return;
    }
    let mut session = 0; windows::Win32::System::RemoteDesktop::ProcessIdToSessionId(GetCurrentProcessId(), &mut session).unwrap(); println!("session {session}");
    let class = w!("probe"); let inst = GetModuleHandleW(None).unwrap();
    RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), lpszClassName: class, hInstance: inst.into(), ..Default::default() });
    let w = CreateWindowExW(WINDOW_EX_STYLE(0), class, w!("probe"), WINDOW_STYLE(0), 0, 0, 0, 0, Some(HWND_MESSAGE), None, Some(inst.into()), None).unwrap();
    println!("register {:?}", RegisterRawInputDevices(&[RAWINPUTDEVICE { usUsagePage: 1, usUsage: 6, dwFlags: RIDEV_INPUTSINK, hwndTarget: w }, RAWINPUTDEVICE { usUsagePage: 1, usUsage: 2, dwFlags: RIDEV_INPUTSINK, hwndTarget: w }], size_of::<RAWINPUTDEVICE>() as u32));
    std::fs::write("note.txt", "").unwrap();
    let front = GetForegroundWindow(); println!("front at start {:?} {}", front.0, title(front));
    let mut pad = std::process::Command::new("notepad.exe").arg("note.txt").spawn().unwrap(); pump(Duration::from_secs(5));
    let mut front = GetForegroundWindow(); println!("front {:?} {} (notepad pid {})", front.0, title(front), pad.id());
    if !title(front).contains("note") { front = FindWindowW(w!("Notepad"), None).unwrap_or_default(); println!("found {:?}; to front {:?}", front.0, SetForegroundWindow(front)); pump(Duration::from_secs(1)); }
    println!("-- keys");
    for (n, s, v, f) in [("right ctrl by scan", 0x1d, 0, KEYEVENTF_SCANCODE | KEYEVENTF_EXTENDEDKEY), ("right ctrl by vk", 0, 0xa3, KEYEVENTF_EXTENDEDKEY), ("right shift by scan", 0x36, 0, KEYEVENTF_SCANCODE), ("F13 by vk", 0, 0x7c, KEYBD_EVENT_FLAGS(0))] {
        println!("{n}"); send(s, v, f); pump(Duration::from_millis(60));
        println!("  async rctrl {} lctrl {} rshift {} f13 {}", GetAsyncKeyState(0xa3) as u16 >> 15, GetAsyncKeyState(0xa2) as u16 >> 15, GetAsyncKeyState(0xa1) as u16 >> 15, GetAsyncKeyState(0x7c) as u16 >> 15);
        send(s, v, f | KEYEVENTF_KEYUP); pump(Duration::from_millis(60)); SEEN.with_borrow_mut(|s| s.drain(..).for_each(|l| println!("  {l}")));
    }
    println!("-- focus"); let mut g = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() }; println!("{:?} focus {:?}", GetGUIThreadInfo(0, &mut g), g.hwndFocus.0);
    let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    let uia: IUIAutomation = CoCreateInstance(&CUIAutomation8, None, CLSCTX_ALL).unwrap(); let t = Instant::now();
    match uia.GetFocusedElement() { Ok(e) => println!("uia {:?} {:?} password {:?} in {:?}", e.CurrentClassName(), e.CurrentName(), e.CurrentIsPassword(), t.elapsed()), Err(e) => println!("uia {e}") }
    println!("-- clipboard"); OpenClipboard(Some(w)).unwrap(); EmptyClipboard().unwrap(); let _ = SetClipboardData(13, None); 
    for name in [w!("ExcludeClipboardContentFromMonitorProcessing"), w!("Clipboard Viewer Ignore")] { let f = RegisterClipboardFormatW(name); put(f, ""); } CloseClipboard().unwrap();
    pump(Duration::from_millis(500)); println!("renders before the paste {}", RENDERS.get());
    send(0, 0x11, KEYBD_EVENT_FLAGS(0)); send(0, 0x56, KEYBD_EVENT_FLAGS(0)); send(0, 0x56, KEYEVENTF_KEYUP); send(0, 0x11, KEYEVENTF_KEYUP); pump(Duration::from_secs(1)); println!("renders after {}", RENDERS.get());
    if let Ok(e) = uia.GetFocusedElement() { let p: Result<IUIAutomationTextPattern> = e.GetCurrentPatternAs(UIA_TextPatternId); println!("text {:?}", p.and_then(|p| p.DocumentRange()).and_then(|r| r.GetText(100))); }
    let _ = pad.kill();
    let _ = ErrorKind::Other;
    println!("-- sound"); use windows::Win32::Media::Audio::*; use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
    let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).unwrap();
    for flow in [eRender, eCapture] { let c = en.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE).unwrap(); for i in 0..c.GetCount().unwrap() { let d = c.Item(i).unwrap(); println!("{flow:?} {}", d.OpenPropertyStore(STGM_READ).unwrap().GetValue(&PKEY_Device_FriendlyName).unwrap()); } }
    for silent in [false, true] { let d = en.GetDefaultAudioEndpoint(eRender, eConsole).unwrap(); let mut keep = None;
        if silent { let c: IAudioClient = d.Activate(CLSCTX_ALL, None).unwrap(); let f = c.GetMixFormat().unwrap(); c.Initialize(AUDCLNT_SHAREMODE_SHARED, 0, 10_000_000, 0, f, None).unwrap(); let r: IAudioRenderClient = c.GetService().unwrap(); let n = c.GetBufferSize().unwrap(); r.GetBuffer(n).unwrap(); r.ReleaseBuffer(n, AUDCLNT_BUFFERFLAGS_SILENT.0 as u32).unwrap(); c.Start().unwrap(); keep = Some((c, r)); }
        let c: IAudioClient = d.Activate(CLSCTX_ALL, None).unwrap(); let f = c.GetMixFormat().unwrap(); let (rate, ch) = ((*f).nSamplesPerSec, (*f).nChannels); c.Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK, 10_000_000, 0, f, None).unwrap(); let cap: IAudioCaptureClient = c.GetService().unwrap(); c.Start().unwrap(); std::thread::sleep(Duration::from_millis(500)); let mut total = 0u32; let mut flags = 0; loop { let (mut p, mut n, mut fl, mut pos, mut qpc) = (std::ptr::null_mut(), 0, 0, 0u64, 0u64); if cap.GetBuffer(&mut p, &mut n, &mut fl, Some(&mut pos), Some(&mut qpc)).is_err() || n == 0 { break; } total += n; flags |= fl; cap.ReleaseBuffer(n).unwrap(); }
        println!("loopback in 500 ms, with a silent stream {silent}: {total} frames at {rate} Hz, {ch} channels, flags {flags}"); drop(keep); }
    println!("media sessions {:?}", windows::Media::Control::GlobalSystemMediaTransportControlsSessionManager::RequestAsync().and_then(|a| a.join()).map(|m| m.GetSessions().and_then(|s| s.Size())));
} }
