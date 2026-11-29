//! Fixture observer for one production Windows `hgs send` child. A hardware
//! breakpoint observes the fixture CLI's pipe writes at NtWriteFile. A passive
//! attach proves the observer can see the verified host and pane before Send.
//! The first Enter holds Send while a second attach captures the pane repaint.

#[cfg(all(windows, target_arch = "x86_64"))]
fn main() -> std::io::Result<std::process::ExitCode> {
    witness::run()
}

#[cfg(not(all(windows, target_arch = "x86_64")))]
fn main() {
    eprintln!("windows_send_witness needs x64 Windows");
    std::process::exit(2);
}

#[cfg(all(windows, target_arch = "x86_64"))]
mod witness {
    use serde_json::{json, Value};
    use std::{
        collections::HashMap,
        env, fs, io,
        mem::size_of,
        os::windows::{
            io::{AsRawHandle, FromRawHandle, OwnedHandle},
            process::CommandExt,
        },
        path::{Path, PathBuf},
        process::{Child, Command, ExitCode, Stdio},
        thread,
        time::{Duration, Instant},
    };
    use windows_sys::Win32::{
        Foundation::{
            CloseHandle, DuplicateHandle, DBG_CONTINUE, DBG_EXCEPTION_NOT_HANDLED,
            DUPLICATE_SAME_ACCESS, EXCEPTION_BREAKPOINT, EXCEPTION_SINGLE_STEP, HANDLE,
            INVALID_HANDLE_VALUE,
        },
        System::{
            Diagnostics::{Debug::*, ToolHelp::*},
            LibraryLoader::{
                GetModuleFileNameW, GetModuleHandleExW, GetModuleHandleW, GetProcAddress,
                GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
                GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            },
            Pipes::GetNamedPipeServerProcessId,
            Threading::{GetCurrentProcess, CREATE_NO_WINDOW, DEBUG_ONLY_THIS_PROCESS},
        },
    };

    pub(super) fn run() -> io::Result<ExitCode> {
        let mut args = env::args_os().skip(1);
        let trace = PathBuf::from(
            args.next()
                .ok_or_else(|| io::Error::other("missing trace path"))?,
        );
        let attach = args
            .next()
            .and_then(|arg| arg.into_string().ok())
            .ok_or_else(|| io::Error::other("missing pane attach request"))?;
        let host_pid = args
            .next()
            .and_then(|arg| arg.to_str()?.parse::<u32>().ok())
            .filter(|pid| *pid != 0)
            .ok_or_else(|| io::Error::other("missing session host PID"))?;
        let cli = PathBuf::from(
            args.next()
                .ok_or_else(|| io::Error::other("missing hgs executable"))?,
        );
        let command: Vec<_> = args.collect();
        if command.len() != 3 || command[0] != "send" || command[2] != "--json" {
            return Err(io::Error::other("expected hgs send SESSION --json"));
        }
        let attach: Value = serde_json::from_str(&attach)?;
        if !attach["target"]["pane"]
            .as_str()
            .is_some_and(|pane| !pane.is_empty())
            || !attach["run_id"].as_str().is_some_and(|run| !run.is_empty())
        {
            return Err(io::Error::other(
                "observer preflight requires a pane and run marker",
            ));
        }
        let witness = Witness {
            cli,
            attach,
            host_pid,
            session: command[1]
                .to_str()
                .ok_or_else(|| io::Error::other("invalid session name"))?
                .to_owned(),
            snapshot: trace.with_extension("pre-enter.json"),
        };
        witness.preflight(&trace.with_extension("preflight.json"))?;
        let mut child = Command::new(&witness.cli)
            .args(command)
            .creation_flags(DEBUG_ONLY_THIS_PROCESS | CREATE_NO_WINDOW)
            .spawn()?;
        let writes = witness.observe_child(&mut child, Phase::Send, Duration::from_secs(30))?;
        fs::write(trace, serde_json::to_vec(&writes)?)?;
        let status = child.wait()?;
        if status.success() && !witness.snapshot.is_file() {
            return Err(io::Error::other(
                "Send exited without an observed Enter on the verified host and pane",
            ));
        }
        Ok(ExitCode::from(status.code().unwrap_or(1) as u8))
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Phase {
        Preflight,
        Send,
    }

    struct Witness {
        cli: PathBuf,
        attach: Value,
        host_pid: u32,
        session: String,
        snapshot: PathBuf,
    }

    impl Witness {
        fn attach_command(&self) -> Command {
            let mut command = Command::new(&self.cli);
            command
                .args([
                    "__host",
                    "attach",
                    &self.attach.to_string(),
                    r#"[{"detach":true}]"#,
                ])
                .stdin(Stdio::null());
            command
        }

        fn verify_attach(&self, path: &Path) -> io::Result<()> {
            let result: Value = serde_json::from_reader(fs::File::open(path)?)?;
            let attached = &result["attached"];
            if !self.attach["target"]["pane"].is_string()
                || attached["pane"] != self.attach["target"]["pane"]
                || attached["name"] != self.session
                || result["sent"] != true
                || !result["output_hex"]
                    .as_str()
                    .is_some_and(|output| !output.is_empty())
            {
                return Err(io::Error::other(
                    "passive attach did not prove the exact pane and return its repaint",
                ));
            }
            Ok(())
        }

        fn preflight(&self, path: &Path) -> io::Result<()> {
            let mut child = self
                .attach_command()
                .creation_flags(DEBUG_ONLY_THIS_PROCESS | CREATE_NO_WINDOW)
                .stdout(fs::File::create(path)?)
                .spawn()?;
            let writes =
                self.observe_child(&mut child, Phase::Preflight, Duration::from_secs(6))?;
            if !child.wait()?.success() {
                return Err(io::Error::other(
                    "observer preflight: passive attach failed before Send",
                ));
            }
            if writes.len() != 1
                || writes[0]["run_id"] != self.attach["run_id"]
                || writes[0]["size"] != self.attach["size"]
            {
                return Err(io::Error::other(format!(
                    "observer preflight: no unique attach write for the expected run and pane on host PID {} (observed {})",
                    self.host_pid, writes.len()
                )));
            }
            self.verify_attach(path)
                .map_err(|error| io::Error::other(format!("observer preflight: {error}")))
        }

        fn observe_child(
            &self,
            child: &mut Child,
            phase: Phase,
            limit: Duration,
        ) -> io::Result<Vec<Value>> {
            let result = observe(
                child.id(),
                child.as_raw_handle(),
                self,
                phase,
                Instant::now() + limit,
            );
            if result.is_err() {
                // Never resume a held, unverified input request.
                let _ = child.kill();
            }
            result.map_err(|error| {
                let phase = if phase == Phase::Preflight {
                    "observer preflight"
                } else {
                    "Send observer"
                };
                io::Error::other(format!("{phase}: {error}"))
            })
        }

        fn capture(&self, deadline: Instant) -> io::Result<()> {
            let mut child = self
                .attach_command()
                .creation_flags(CREATE_NO_WINDOW)
                .stdout(fs::File::create(&self.snapshot)?)
                .spawn()?;
            let until = deadline.min(Instant::now() + Duration::from_secs(5));
            while Instant::now() < until {
                if let Some(status) = child.try_wait()? {
                    return if status.success() {
                        self.verify_attach(&self.snapshot)
                    } else {
                        Err(io::Error::other(format!("Enter snapshot exited {status}")))
                    };
                }
                thread::sleep(Duration::from_millis(10));
            }
            let _ = child.kill();
            let _ = child.wait();
            Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "Enter snapshot timed out",
            ))
        }
    }

    // The production pipe writer uses overlapped I/O. Break at the native
    // write entry, below the Win32 wrapper or any alternate wrapper thunk.
    fn write_address(pid: u32) -> io::Result<u64> {
        let mut name = [0u16; 260];
        let mut module = std::ptr::null_mut();
        let local = unsafe {
            let ntdll = GetModuleHandleW(windows_sys::core::w!("ntdll.dll"));
            let address = GetProcAddress(ntdll, c"NtWriteFile".as_ptr().cast())
                .ok_or_else(io::Error::last_os_error)? as usize;
            if GetModuleHandleExW(
                GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS
                    | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
                address as *const u16,
                &mut module,
            ) == 0
            {
                return Err(io::Error::last_os_error());
            }
            address
        };
        let count = unsafe { GetModuleFileNameW(module, name.as_mut_ptr(), name.len() as u32) };
        if count == 0 || count as usize == name.len() {
            return Err(io::Error::other("cannot name the native write module"));
        }
        let name = String::from_utf16_lossy(&name[..count as usize]);
        let leaf = Path::new(&name)
            .file_name()
            .and_then(|leaf| leaf.to_str())
            .ok_or_else(|| io::Error::other("missing native write module name"))?;
        let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPMODULE, pid) };
        if snapshot == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: this handle is a new snapshot owned by this observer.
        let snapshot = unsafe { OwnedHandle::from_raw_handle(snapshot) };
        let mut entry = MODULEENTRY32W {
            dwSize: size_of::<MODULEENTRY32W>() as u32,
            ..Default::default()
        };
        let mut found = unsafe { Module32FirstW(snapshot.as_raw_handle(), &mut entry) };
        while found != 0 {
            let end = entry
                .szModule
                .iter()
                .position(|&word| word == 0)
                .unwrap_or(entry.szModule.len());
            if String::from_utf16_lossy(&entry.szModule[..end]).eq_ignore_ascii_case(leaf) {
                return Ok((entry.modBaseAddr as usize + (local - module as usize)) as u64);
            }
            found = unsafe { Module32NextW(snapshot.as_raw_handle(), &mut entry) };
        }
        Err(io::Error::other(
            "debugged hgs did not load the native write module",
        ))
    }

    // Windows requires a 16-byte aligned x64 CONTEXT at the API boundary.
    #[repr(align(16))]
    struct AlignedContext(CONTEXT);

    fn thread_context(thread: HANDLE) -> io::Result<AlignedContext> {
        let mut context = AlignedContext(CONTEXT {
            ContextFlags: CONTEXT_CONTROL_AMD64
                | CONTEXT_INTEGER_AMD64
                | CONTEXT_DEBUG_REGISTERS_AMD64,
            ..Default::default()
        });
        // The debug event holds the thread stopped.
        if unsafe { GetThreadContext(thread, &mut context.0) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(context)
    }

    fn set_context(thread: HANDLE, context: &AlignedContext) -> io::Result<()> {
        if unsafe { SetThreadContext(thread, &context.0) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    fn arm(thread: HANDLE, address: u64) -> io::Result<()> {
        let mut context = thread_context(thread)?;
        context.0.Dr0 = address;
        // Enable the local execution breakpoint in DR0.
        context.0.Dr7 = 1;
        set_context(thread, &context)
    }

    fn observe(
        pid: u32,
        process: HANDLE,
        witness: &Witness,
        phase: Phase,
        deadline: Instant,
    ) -> io::Result<Vec<Value>> {
        let mut threads = HashMap::new();
        let mut address = None;
        let mut writes = Vec::new();
        let mut saw_enter = false;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(io::Error::other("debugged hgs timed out"));
            }
            let mut event = DEBUG_EVENT::default();
            if unsafe { WaitForDebugEvent(&mut event, left.as_millis().max(1) as u32) } == 0 {
                return Err(io::Error::last_os_error());
            }
            if event.dwProcessId != pid {
                return Err(io::Error::other("unexpected debuggee"));
            }
            let tid = event.dwThreadId;
            let mut status = DBG_CONTINUE;
            // SAFETY: the event code selects the active union member. Debug
            // event thread handles live until the corresponding exit event.
            unsafe {
                match event.dwDebugEventCode {
                    CREATE_PROCESS_DEBUG_EVENT => {
                        let created = event.u.CreateProcessInfo;
                        close_image(created.hFile);
                        threads.insert(tid, created.hThread);
                    }
                    CREATE_THREAD_DEBUG_EVENT => {
                        let thread = event.u.CreateThread.hThread;
                        if let Some(address) = address {
                            arm(thread, address)?;
                        }
                        threads.insert(tid, thread);
                    }
                    EXIT_THREAD_DEBUG_EVENT => {
                        threads.remove(&tid);
                    }
                    LOAD_DLL_DEBUG_EVENT => close_image(event.u.LoadDll.hFile),
                    EXCEPTION_DEBUG_EVENT => {
                        let fault = event.u.Exception.ExceptionRecord;
                        if address.is_none() && fault.ExceptionCode == EXCEPTION_BREAKPOINT {
                            let write_file = write_address(pid)?;
                            for &thread in threads.values() {
                                arm(thread, write_file)?;
                            }
                            address = Some(write_file);
                        } else if fault.ExceptionCode == EXCEPTION_SINGLE_STEP
                            && address == Some(fault.ExceptionAddress as u64)
                        {
                            let thread = threads[&tid];
                            let mut context = thread_context(thread)?;
                            if let Some(frame) = observed_frame(process, &context.0, phase)? {
                                let server = host_pid(process, context.0.Rcx as HANDLE)?;
                                if server != witness.host_pid
                                    || frame["target"] != witness.attach["target"]
                                {
                                    return Err(io::Error::other(format!(
                                        "observed {} on host PID {server} pane {}, expected PID {} pane {}",
                                        frame["op"], frame["target"]["pane"], witness.host_pid,
                                        witness.attach["target"]["pane"]
                                    )));
                                }
                                if phase == Phase::Send
                                    && !saw_enter
                                    && frame["op"] == "send_keys"
                                    && frame["keys"] == json!([{"named": "Enter"}])
                                {
                                    // The native write has not started. Require the
                                    // same pane/run's repaint before releasing Enter.
                                    witness.capture(deadline)?;
                                    saw_enter = true;
                                }
                                writes.push(frame);
                                if writes.len() > 16 {
                                    return Err(io::Error::other(
                                        "too many host writes from the fixture",
                                    ));
                                }
                            }
                            // Resume the original instruction once instead of
                            // trapping again at the same address.
                            context.0.Dr6 = 0;
                            context.0.EFlags |= 1 << 16;
                            set_context(thread, &context)?;
                        } else {
                            status = DBG_EXCEPTION_NOT_HANDLED;
                        }
                    }
                    _ => {}
                }
                if ContinueDebugEvent(pid, tid, status) == 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            if event.dwDebugEventCode == EXIT_PROCESS_DEBUG_EVENT {
                return Ok(writes);
            }
        }
    }

    unsafe fn close_image(file: HANDLE) {
        if !file.is_null() {
            unsafe { CloseHandle(file) };
        }
    }

    fn host_pid(process: HANDLE, handle: HANDLE) -> io::Result<u32> {
        let mut duplicate = std::ptr::null_mut();
        // Retain only the handle used by the stopped fixture write.
        if unsafe {
            DuplicateHandle(
                process,
                handle,
                GetCurrentProcess(),
                &mut duplicate,
                0,
                0,
                DUPLICATE_SAME_ACCESS,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        let duplicate = unsafe { OwnedHandle::from_raw_handle(duplicate) };
        let mut pid = 0;
        if unsafe { GetNamedPipeServerProcessId(duplicate.as_raw_handle(), &mut pid) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(pid)
    }

    fn read_memory(process: HANDLE, address: u64, buffer: &mut [u8]) -> io::Result<()> {
        let mut read = 0;
        if unsafe {
            ReadProcessMemory(
                process,
                address as _,
                buffer.as_mut_ptr().cast(),
                buffer.len(),
                &mut read,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        if read != buffer.len() {
            return Err(io::Error::other(
                "partial read of the stopped fixture write",
            ));
        }
        Ok(())
    }

    fn observed_frame(
        process: HANDLE,
        context: &CONTEXT,
        phase: Phase,
    ) -> io::Result<Option<Value>> {
        // At x64 NtWriteFile entry the buffer and length are stack arguments 6
        // and 7, after the return address and the four register shadow slots.
        let mut arguments = [0; 12];
        read_memory(process, context.Rsp + 0x30, &mut arguments)?;
        let address = u64::from_le_bytes(arguments[..8].try_into().unwrap());
        let length = u32::from_le_bytes(arguments[8..].try_into().unwrap()) as usize;
        if !(6..=4096).contains(&length) {
            return Ok(None);
        }
        let mut bytes = vec![0u8; length];
        read_memory(process, address, &mut bytes)?;
        if u32::from_le_bytes(bytes[..4].try_into().unwrap()) as usize != length - 4
            || bytes[4] != 0
        {
            return Ok(None);
        }
        let Ok(frame) = serde_json::from_slice::<Value>(&bytes[5..]) else {
            return Ok(None);
        };
        let observed = match phase {
            Phase::Preflight => frame["op"] == "attach",
            Phase::Send => matches!(frame["op"].as_str(), Some("paste" | "send_keys")),
        };
        Ok(observed.then_some(frame))
    }
}
