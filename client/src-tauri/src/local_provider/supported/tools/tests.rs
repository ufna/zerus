use super::*;
use sha2::{Digest, Sha256};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;

const PROGRAM: &str = r#"
import json,os,sys
from pathlib import Path
assert sys.flags.isolated and sys.flags.no_site
assert 'HOME' not in os.environ
v=json.load(sys.stdin)
dir=Path(v['registry'])
def log(name):
    with (dir/name).open('a') as f: f.write('1')
log('started')
assert set(v)=={'registry','generation','provider','version','digest','operation','values','expect'}
assert v['values']['input']==str(dir/'sample.txt')
assert v['values']['use']==True
assert v['values']['extra']==None
assert v['values']['mode']=='read'
if v['expect'] is None:
    review=dict(status='review',scopeSha256='f'*64,review=[dict(label='Input',value=v['values']['input'])])
    if (dir/'absent').exists() and not (dir/'applied').exists(): review.update(unapplied=True)
    if (dir/'lookup').exists(): review.update(lookupOnly=True)
    print(json.dumps(review))
else:
    assert v['expect']=='f'*64
    if (dir/'early').exists(): sys.exit(9)
    log('looked_up' if (dir/'lookup').exists() else 'applied')
    if (dir/'lost').exists(): sys.exit(9)
    print(json.dumps(dict(status='done',message='Recorded')))
"#;

fn descriptor() -> Value {
    json!({"version":1,"label":"Summarize","actions":[
    {"id":"summary","label":"Check","description":"Measure a file.","fields":[
        {"id":"input","kind":"file","label":"Data","optional":false},
        {"id":"extra","kind":"folder","label":"Notes","optional":true},
        {"id":"mode","kind":"choice","label":"Operation","optional":false,"choices":["read","write"]},
        {"id":"use","kind":"toggle","label":"Measure","optional":false},
        {"id":"title","kind":"text","label":"Title","optional":true}
    ]}]})
}
struct TestUI {
    _temp: tempfile::TempDir,
    root: PathBuf,
    picks: RefCell<VecDeque<PathBuf>>,
    approve: Cell<bool>,
    dialogs: RefCell<Vec<String>>,
    stale: Cell<bool>,
    after: Cell<Option<fn(&TestUI)>>,
}
impl Interface for TestUI {
    fn pick(&self, _: &str, folder: bool) -> Result<Option<PathBuf>> {
        assert!(!folder);
        Ok(self.picks.borrow_mut().pop_front())
    }
    fn check(&self, _: &Path, _: &Value) -> Result<()> {
        if self.stale.get() {
            return Err("stale");
        }
        Ok(())
    }
    fn approve(&self, _: &str, body: &str, _: &str) -> Result<bool> {
        self.dialogs.borrow_mut().push(body.into());
        if let Some(after) = self.after.take() {
            after(self)
        }
        Ok(self.approve.get())
    }
}
impl TestUI {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().canonicalize().unwrap();
        let root = base.join("registry");
        fs::create_dir(&root).unwrap();
        fs::write(root.join("sample.txt"), b"data").unwrap();
        let mut lines = String::new();
        for (name, data) in [
            ("tool.py", PROGRAM.to_string()),
            ("tool.json", descriptor().to_string()),
        ] {
            lines += &format!("{:x}  {name}\n", Sha256::digest(data.as_bytes()));
            fs::write(base.join(name), data).unwrap();
        }
        let list = base.join("SHA256SUMS");
        fs::write(&list, lines).unwrap();
        Self {
            _temp: dir,
            root,
            picks: RefCell::new(VecDeque::from([list])),
            dialogs: RefCell::default(),
            approve: Cell::new(true),
            stale: Cell::new(false),
            after: Cell::new(None),
        }
    }
    fn request(&self, action: &str) -> Value {
        json!({"op":"tool","id":"example.summary","generation":"a".repeat(32),"digest":"1".repeat(64),"action":action})
    }
    fn call(&self, req: &Value) -> Result<Value> {
        dispatch(&self.root, req, self)
    }
    fn setup(&self) -> Value {
        let panel = self.call(&self.request("connect")).unwrap();
        assert_eq!(panel["status"], "connected");
        assert_eq!(self.call(&self.request("info")).unwrap(), panel);
        assert!(self.dialogs.borrow()[0].contains(panel["kit"].as_str().unwrap()));
        assert!(!self.root.join("started").exists());
        let mut run = self.request("run");
        run["kit"] = panel["kit"].clone();
        run["operation"] = json!("summary");
        run["values"] = json!({"input":true,"extra":false,"mode":"read","use":true,"title":""});
        self.input();
        run
    }
    fn input(&self) {
        self.picks
            .borrow_mut()
            .push_back(self.root.join("sample.txt"))
    }
}
#[test]
fn no_execution_on_connect_inspect_or_disconnect() {
    let ui = TestUI::new();
    let run = ui.setup();
    let mut other = ui.request("info");
    other["generation"] = json!("c".repeat(32));
    assert_eq!(ui.call(&other).unwrap()["status"], "disconnected");
    let mut forget = ui.request("disconnect");
    forget["kit"] = run["kit"].clone();
    assert_eq!(ui.call(&forget).unwrap()["status"], "disconnected");
    assert_eq!(ui.call(&run), Err("stale"));
    assert!(!ui.root.join("started").exists());
}
#[test]
fn no_authority_from_webview_or_another_installation() {
    let ui = TestUI::new();
    let req = ui.setup();
    let row = json!({"id":req["id"],"generation":req["generation"],"digest":req["digest"],"enabled":true,"session":{"phase":"active"}});
    let mut list = json!({"providers":[row]});
    assert_eq!(active(&list, &req), Ok(()));
    list["providers"][0]["session"]["phase"] = json!("closing");
    assert_eq!(active(&list, &req), Err("stale"));
    for (field, val) in [
        ("path", json!("/tmp/a")),
        ("expect", json!("a".repeat(64))),
        ("action", json!("apply")),
        ("generation", json!("../../x")),
        ("kit", json!("b".repeat(64))),
        ("id", json!("example.other")),
        ("operation", json!("not-listed")),
        ("digest", json!("d".repeat(64))),
    ] {
        let mut invalid = req.clone();
        invalid[field] = val;
        assert!(ui.call(&invalid).is_err(), "{field}");
    }
    for (field, val) in [
        ("input", json!("/tmp/a")),
        ("extra", json!(42)),
        ("new", json!(false)),
        ("mode", json!("exec")),
        ("title", json!("bad\u{202e}")),
        ("use", json!(1)),
    ] {
        let mut invalid = req.clone();
        invalid["values"][field] = val;
        assert_eq!(ui.call(&invalid), Err("invalid"));
    }
    assert_eq!(ui.picks.borrow().len(), 1);
    assert!(!ui.root.join("started").exists());
}
#[test]
fn preview_can_be_cancelled_and_only_the_exact_review_is_applied() {
    if !program_available() {
        return;
    }
    let ui = TestUI::new();
    let req = ui.setup();
    ui.approve.set(false);
    assert_eq!(ui.call(&req).unwrap()["status"], "cancelled");
    assert_eq!(fs::read(ui.root.join("started")).unwrap(), b"1");
    assert!(ui.dialogs.borrow()[1].contains("sample.txt"));
    assert!(!ui.root.join("applied").exists());
    ui.input();
    ui.approve.set(true);
    assert_eq!(
        ui.call(&req).unwrap(),
        json!({"status":"done","message":"Recorded"})
    );
    assert_eq!(fs::read(ui.root.join("applied")).unwrap(), b"1");
}
#[test]
fn delayed_decisions_recheck_both_the_kit_and_installation() {
    if !program_available() {
        return;
    }
    for stale in [false, true] {
        let ui = TestUI::new();
        let req = ui.setup();
        if stale {
            ui.after.set(Some(|u| u.stale.set(true)))
        } else {
            ui.after.set(Some(|u| {
                fs::write(u.root.parent().unwrap().join("tool.py"), "pass").unwrap()
            }))
        }
        assert_eq!(ui.call(&req), Err(if stale { "stale" } else { "changed" }));
        assert!(!ui.root.join("applied").exists());
    }
}
#[test]
fn concurrent_run_is_busy_and_a_lost_receipt_is_never_replayed() {
    if !program_available() {
        return;
    }
    let ui = TestUI::new();
    let req = ui.setup();
    let held = trust::load(&ui.root, &req).unwrap().unwrap();
    held.hold(&ui.root, &req).unwrap();
    assert_eq!(ui.call(&req), Err("busy"));
    drop(held);
    fs::write(ui.root.join("lost"), "").unwrap();
    assert_eq!(ui.call(&req), Err("unknown"));
    assert_eq!(ui.call(&ui.request("info")).unwrap()["status"], "connected");
    assert_eq!(fs::read(ui.root.join("applied")).unwrap(), b"1");
}
#[test]
fn reject_ambiguous_forms_and_responses() {
    for field in [
        json!({"choices":[]}),
        json!({"id":"Wrong!"}),
        json!({"label":"x\ny"}),
    ] {
        let mut value = descriptor();
        value["actions"][0]["fields"][0]
            .as_object_mut()
            .unwrap()
            .extend(field.as_object().unwrap().clone());
        assert!(Descriptor::parse(value).is_err())
    }
    for reply in [
        json!({"status":"review","review":[],"scopeSha256":"a".repeat(64)}),
        json!({"status":"review","review":[{"label":"A","value":"B"}],"scopeSha256":"a".repeat(64),"unapplied":true,"lookupOnly":true}),
        json!({"status":"review","review":[{"label":"A","value":"B"}],"scopeSha256":"a".repeat(64),"lookupOnly":"yes"}),
        json!({"status":"done","ticket":"hidden","message":"ok"}),
        json!({"status":"done","message":"warning\napproved"}),
    ] {
        assert!(protocol::response(reply.to_string().as_bytes(), false).is_err());
        assert!(matches!(
            protocol::response(reply.to_string().as_bytes(), true),
            Err("unknown")
        ));
    }
}

#[test]
fn reset_requires_a_damaged_record_and_explicit_confirmation() {
    let ui = TestUI::new();
    let run = ui.setup();
    let reset = ui.request("reset");
    assert_eq!(ui.call(&reset), Err("stale"));
    fs::write(trust::path(&ui.root, &run), b"{").unwrap();
    assert_eq!(ui.call(&ui.request("info")), Err("damaged"));
    ui.approve.set(false);
    assert_eq!(ui.call(&reset).unwrap()["status"], "cancelled");
    assert_eq!(ui.call(&ui.request("info")), Err("damaged"));
    ui.approve.set(true);
    assert_eq!(ui.call(&reset).unwrap()["status"], "disconnected");
    assert_eq!(
        ui.call(&ui.request("info")).unwrap()["status"],
        "disconnected"
    );
    assert!(!ui.root.join("started").exists())
}

#[test]
fn last_receipt_survives_retirement_and_lost_outcome_refuses_a_second_apply() {
    if !program_available() {
        return;
    }
    let ui = TestUI::new();
    let run = ui.setup();
    let read = ui.request("receipt");
    assert_eq!(ui.call(&read).unwrap()["status"], "empty");
    fs::write(ui.root.join("lost"), "").unwrap();
    assert_eq!(ui.call(&run), Err("unknown"));
    assert_eq!(ui.call(&read).unwrap()["status"], "unknown");
    fs::remove_file(ui.root.join("lost")).unwrap();
    ui.input();
    assert_eq!(ui.call(&run).unwrap()["status"], "unknown");
    assert_eq!(fs::read(ui.root.join("applied")).unwrap(), b"1");
    ui.stale.set(true);
    let mut inactive = read.clone();
    inactive["generation"] = json!("e".repeat(32));
    let last = ui.call(&inactive).unwrap();
    assert_eq!(last["operation"], "summary");
    assert_eq!(last["scope"], "f".repeat(64));
    assert!(!last.to_string().contains("sample.txt"));
    assert_eq!(ui.call(&run), Err("stale"))
}

#[test]
fn the_child_keeps_the_receipt_busy_if_the_desktop_exits() {
    use std::process::Command;
    if !program_available() {
        return;
    }
    let ui = TestUI::new();
    let req = ui.setup();
    let binding = trust::load(&ui.root, &req).unwrap().unwrap();
    let reserve = receipt::Receipt::new(&ui.root, &req);
    reserve
        .reserve(&ui.root, &req, &binding, &"d".repeat(64), "Check", None)
        .unwrap();
    let script = ui.root.join("slow.py");
    fs::write(
        &script,
        r#"import sys,os
os.write(1,b'ready\n')
sys.stdin.read(1)
print('{"status":"done","message":"Saved"}')"#,
    )
    .unwrap();
    let params = reserve.args(script.to_str().unwrap().into()).unwrap();
    let mut child = Command::new(PYTHON)
        .args(&params)
        .env_clear()
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    drop(reserve);
    let mut line = [0; 6];
    child.stdout.take().unwrap().read_exact(&mut line).unwrap();
    assert_eq!(&line, b"ready\n");
    ui.stale.set(true);
    assert_eq!(
        ui.call(&ui.request("receipt")).unwrap()["status"],
        "running"
    );
    ui.stale.set(false);
    assert_eq!(ui.call(&req), Err("busy"));
    drop(child.stdin.take());
    assert!(child.wait().unwrap().success());
    ui.stale.set(true);
    let last = ui.call(&ui.request("receipt")).unwrap();
    assert_eq!(last["status"], "done");
    assert_eq!(last["message"], "Saved");
    let last = receipt::previous(&ui.root, &req).unwrap();
    let replacement = receipt::Receipt::new(&ui.root, &req);
    replacement
        .reserve(
            &ui.root,
            &req,
            &binding,
            &"c".repeat(64),
            "Check",
            last.as_ref(),
        )
        .unwrap();
    // A child delayed until after a new reservation must not enter the kit.
    let old = Command::new(PYTHON)
        .args(&params)
        .env_clear()
        .output()
        .unwrap();
    assert!(!old.status.success() && old.stdout.is_empty());
    assert_eq!(
        replacement.result(&ui.root, &req).unwrap()["status"],
        "refused"
    )
}

#[test]
#[ignore = "Requires Bubblewrap on Linux or Apple developer tools on macOS, plus Git and a C compiler"]
fn installed_companion_round_trip() {
    use std::io::{BufRead, BufReader, Write};
    use std::process::{Command, Stdio};
    struct Scripted {
        workspace: PathBuf,
        picks: RefCell<VecDeque<PathBuf>>,
        accept: bool,
    }
    impl Interface for Scripted {
        fn check(&self, root: &Path, req: &Value) -> Result<()> {
            let list = exchange_with(root, &json!({"op":"list"}), Path::new("/usr/bin/false"))?;
            active(&list, req)
        }
        fn pick(&self, _: &str, folder: bool) -> Result<Option<PathBuf>> {
            let path = self
                .picks
                .borrow_mut()
                .pop_front()
                .unwrap()
                .canonicalize()
                .unwrap();
            assert!(path.starts_with(&self.workspace));
            assert_eq!(path.is_dir(), folder);
            Ok(Some(path))
        }
        fn approve(&self, _: &str, body: &str, _: &str) -> Result<bool> {
            assert!(!body.is_empty());
            Ok(self.accept)
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path().canonicalize().unwrap();
    let mut fixture = Command::new(PYTHON)
        .arg("-ISB")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/provider_companion.py"))
        .env_clear()
        .env("TMPDIR", &workspace)
        .env("HOME", &workspace)
        .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
        .env("LC_ALL", "en_US.UTF-8")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut completed = 0;
    for input in BufReader::new(fixture.stdout.take().unwrap()).lines() {
        let msg: Value = serde_json::from_str(&input.unwrap()).unwrap();
        let root = Path::new(msg["registry"].as_str().unwrap());
        assert!(root.canonicalize().unwrap().starts_with(&workspace));
        let ui = Scripted {
            workspace: workspace.clone(),
            picks: RefCell::new(serde_json::from_value(msg["picks"].clone()).unwrap()),
            accept: msg["accept"] == true,
        };
        let reply = dispatch(root, &msg["request"], &ui).unwrap();
        assert!(ui.picks.borrow().is_empty());
        eprintln!(
            "{} {} {}",
            msg["request"]["action"], msg["request"]["operation"], reply["status"]
        );
        writeln!(fixture.stdin.as_mut().unwrap(), "{reply}").unwrap();
        if reply["status"] == "done" {
            completed += 1
        }
    }
    assert!(fixture.wait().unwrap().success());
    assert!(completed >= 5);
}

#[test]
fn no_start_or_proven_non_admission_allows_a_new_explicit_review() {
    if !program_available() {
        return;
    }
    let ui = TestUI::new();
    let req = ui.setup();
    let binding = trust::load(&ui.root, &req).unwrap().unwrap();
    let missing = receipt::Receipt::new(&ui.root, &req);
    missing
        .reserve(&ui.root, &req, &binding, &"f".repeat(64), "Check", None)
        .unwrap();
    let delayed = missing.args("/never".into()).unwrap();
    assert_eq!(missing.result(&ui.root, &req).unwrap()["status"], "refused");
    let late = std::process::Command::new(PYTHON)
        .args(delayed)
        .env_clear()
        .output()
        .unwrap();
    assert!(!late.status.success() && late.stdout.is_empty());
    fs::write(ui.root.join("early"), "").unwrap();
    assert_eq!(ui.call(&req), Err("unknown"));
    assert!(!ui.root.join("applied").exists());
    fs::remove_file(ui.root.join("early")).unwrap();
    fs::write(ui.root.join("absent"), "").unwrap();
    ui.approve.set(false);
    ui.input();
    assert_eq!(ui.call(&req).unwrap()["status"], "cancelled");
    assert!(!ui.root.join("applied").exists());
    ui.input();
    ui.approve.set(true);
    assert_eq!(ui.call(&req).unwrap()["status"], "done");
    assert_eq!(fs::read(ui.root.join("applied")).unwrap(), b"1");
}

#[test]
fn an_interrupted_lookup_can_be_reviewed_again_without_repeating_an_effect() {
    if !program_available() {
        return;
    }
    let ui = TestUI::new();
    let req = ui.setup();
    fs::write(ui.root.join("lookup"), "").unwrap();
    fs::write(ui.root.join("lost"), "").unwrap();
    assert_eq!(ui.call(&req), Err("unknown"));
    fs::remove_file(ui.root.join("lost")).unwrap();
    ui.approve.set(false);
    ui.input();
    assert_eq!(ui.call(&req).unwrap()["status"], "cancelled");
    assert_eq!(fs::read(ui.root.join("looked_up")).unwrap(), b"1");
    ui.input();
    ui.approve.set(true);
    assert_eq!(ui.call(&req).unwrap()["status"], "done");
    assert_eq!(fs::read(ui.root.join("looked_up")).unwrap(), b"11");
    assert!(!ui.root.join("applied").exists());
}

#[test]
fn removal_during_confirmation_leaves_no_receipt() {
    if !program_available() {
        return;
    }
    let ui = TestUI::new();
    let req = ui.setup();
    ui.after.set(Some(|u| {
        trust::forget(&u.root, &u.request("info")).unwrap()
    }));
    assert_eq!(ui.call(&req), Err("stale"));
    assert_eq!(ui.call(&ui.request("receipt")).unwrap()["status"], "empty");
    assert!(!ui.root.join("applied").exists());
}

#[test]
fn short_registry_and_receipt_reads_do_not_lose_an_approval() {
    fn hold_then_release(file: fs::File) -> std::thread::JoinHandle<()> {
        file.try_lock_shared().unwrap();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(45));
            drop(file);
        })
    }
    let ui = TestUI::new();
    let req = ui.setup();
    let binding = trust::load(&ui.root, &req).unwrap().unwrap();
    binding.hold(&ui.root, &req).unwrap();
    let pause = hold_then_release(fs::File::open(&ui.root).unwrap());
    let reservation = receipt::Receipt::new(&ui.root, &req);
    reservation
        .reserve(&ui.root, &req, &binding, &"f".repeat(64), "Check", None)
        .unwrap();
    pause.join().unwrap();
    let path = reservation.args("script".into()).unwrap()[3].clone();
    let check = hold_then_release(fs::File::open(path).unwrap());
    assert_eq!(
        reservation.result(&ui.root, &req).unwrap()["status"],
        "refused"
    );
    check.join().unwrap();
}
