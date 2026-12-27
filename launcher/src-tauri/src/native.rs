// SPDX-License-Identifier: GPL-3.0-or-later
//! Suspect Native: Darner's native program (git.gtahub.st/TrustNo1/Darner, GPL-3.0-or-later; its port of the game is
//! from Hustler by CoinTosser), started and followed from this launcher.
//!
//! `suspect-native.exe run <game> [--console <which>]` makes what is missing from the player's own copy of the game (in
//! `native\` beside itself), starts the game's own program `native\suspect-native.exe` without pipes and ends some ten seconds
//! after the game began. The game may start itself again from its menu, and what was not compiled before play is made
//! by `suspect-native.exe native-later` once the game is closed. So a session here lasts while a program runs from
//! `native\suspect-native.exe` that no helper of Darner's started, and not while the program we started does.
//!
//! Everything of Native lies in `<home>\native`: the program, what it makes, and its own data, cache and logs
//! (`home\`, given as `DARNER_HOME`), apart from Classic's. Its switches are `DARNER_*`; none is taken from the PC's
//! own environment. The way a launcher hands a start on and tells how far it is was first done for this engine by
//! Polka (`native/apps/game/src/polka_core.rs`).

use crate::engine::{self, Ended, Progress, Running, Start};
use crate::gpu::{Arch, Pc};
use crate::home::{self, Config, Home, GAME_EXE};
use crate::rate::Rate;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub const NATIVE: &str = "native";
pub const CLASSIC: &str = "classic";
/// Native's program, and the name of the game's program it makes (its `PROGRAM`).
const STARTER: &str = "suspect-native.exe";
/// What both were called before: in the builds of 3.0.0 before it had this name, and Darner's own. An install of
/// then is one to replace, not none.
const STARTER_BEFORE: [&str; 2] = ["victory-suspect-native.exe", "darner.exe"];
const NOTE: &str = "suspect-native.json";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// How long a game that started itself again (F1's restart) may take to be there once the one before is gone.
const AGAIN: Duration = Duration::from_secs(3);

pub fn dir(home: &Home) -> PathBuf {
    home.root.join(NATIVE)
}

fn starter(home: &Home) -> PathBuf {
    dir(home).join(STARTER)
}

/// The game's own program, which Darner makes from the player's copy.
fn program(home: &Home) -> PathBuf {
    dir(home).join(NATIVE).join(STARTER)
}

/// Darner's folder: its data (saved games, settings), cache and logs.
pub fn darner_home(home: &Home) -> PathBuf {
    dir(home).join("home")
}

/// What the launcher wrote beside Darner's program when it put it there.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Note {
    /// Suspect's own number for it (`v3.0.0`).
    pub version: String,
    pub exe_sha256: String,
    pub installed: u64,
    /// The program there is the one from before it had our name: no start runs it, and [`install`] replaces it.
    /// Never written down.
    #[serde(skip)]
    pub old: bool,
}

pub fn installed(home: &Home) -> Option<Note> {
    let old = !starter(home).is_file();
    (!old || STARTER_BEFORE.iter().any(|before| dir(home).join(before).is_file())).then(|| Note { old, ..std::fs::read(dir(home).join(NOTE)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default() })
}

/// Whether an install noted as `noted` is no later than the release `tag`. The builds of 3.0.0 before it had a number of
/// ours were noted by the date of the Darner they are made from (`v2026.12.25.01`): earlier than any number.
pub fn no_later_than(noted: &str, tag: &str) -> bool {
    let noted = engine::version_key(noted);
    noted.0 >= 2000 || noted <= engine::version_key(tag)
}

/// The program a start runs: the one with our name.
fn usable(home: &Home) -> Result<Note, String> {
    match installed(home) {
        Some(note) if note.old => Err("native:old_engine".into()),
        Some(note) => Ok(note),
        None => Err("native:no_engine".into()),
    }
}

/// Puts a `suspect-native.exe` in Native's place, whole or not at all, and notes which it is. What Darner made beside the one
/// before stays: it makes again only what another version needs. So does all of `home\` (saved games, settings, cache
/// and logs), also of an install from before the program had our name.
pub fn install(home: &Home, from: &Path, version: &str) -> Result<Note, String> {
    use sha2::Digest;
    // Darner's own helper may still run from this very file, making pipelines behind a closed game: it is told to
    // stop, and a file that is still in use is not written over.
    stop_later(home);
    if running() || compiling(home) {
        return Err("running".into());
    }
    let bytes = std::fs::read(from).map_err(|e| format!("{}: {e}", from.display()))?;
    if !bytes.starts_with(b"MZ") {
        return Err("native:not_a_program".into());
    }
    std::fs::create_dir_all(dir(home)).map_err(|e| e.to_string())?;
    home::write_atomic(&starter(home), &bytes)?;
    // (Before it had this name, both programs were called so.)
    for old in STARTER_BEFORE.iter().flat_map(|before| [dir(home).join(before), dir(home).join(NATIVE).join(before)]) {
        let _ = std::fs::remove_file(old);
    }
    let note = Note { version: version.into(), exe_sha256: hex::encode(sha2::Sha256::digest(&bytes)), installed: home::now(), old: false };
    home::write_atomic(&dir(home).join(NOTE), serde_json::to_string(&note).map_err(|e| e.to_string())?.as_bytes())?;
    Ok(note)
}

// ---- which engine ----

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
pub struct Info {
    pub installed: bool,
    pub version: String,
    /// "ok", or why this PC does not run it.
    pub verdict: String,
    /// What the card says alone, also of an engine that is not installed.
    pub gpu: String,
    /// A release to install, or a newer one than the one here, is known (lib.rs says).
    pub offered: bool,
    /// Installed, but the program from before it had our name: to be replaced before it plays (`native_update`).
    pub old: bool,
}

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
pub struct Engines {
    pub active: &'static str,
    pub native: Info,
    pub classic: Info,
}

/// Whether this PC's card runs Native, by what the card itself answers and no maker's name.
pub fn verdict(pc: &Pc) -> &'static str {
    pc.features.native
}

pub fn engines(home: &Home, cfg: &Config, pc: &Pc) -> Engines {
    let native = installed(home);
    let classic = engine::chosen(home, cfg);
    let info = |there: bool, version: String, verdict: &str| Info { installed: there, version, verdict: if there { verdict.into() } else { "no_engine".into() }, gpu: verdict.into(), ..Info::default() };
    let old = native.as_ref().is_some_and(|n| n.old);
    let native = Info { old, ..info(native.is_some(), native.map(|n| n.version).unwrap_or_default(), verdict(pc)) };
    let classic = info(classic.is_some(), classic.map(|c| c.version).unwrap_or_default(), pc.features.classic);
    Engines { active: pick(&cfg.engine, &native, &classic), native, classic }
}

/// The engine a start takes: the last one chosen while it is installed; Classic, the safe one, for a player who never
/// chose and has it; with neither installed, Classic unless only Native runs on the card. The card decides before the
/// choice does: Classic chosen on a card of NVIDIA's is not taken on the card of another maker that came after it, where Native is installed and runs.
fn pick(chosen: &str, native: &Info, classic: &Info) -> &'static str {
    match chosen {
        NATIVE if native.installed => NATIVE,
        _ if native.installed && native.verdict == "ok" && classic.verdict != "ok" => NATIVE,
        _ if classic.installed => CLASSIC,
        _ if native.installed => NATIVE,
        _ if classic.gpu != "ok" && native.gpu == "ok" => NATIVE,
        _ => CLASSIC,
    }
}

pub fn active(home: &Home, cfg: &Config, pc: &Pc) -> &'static str {
    engines(home, cfg, pc).active
}

// ---- a start ----

/// What Darner's own fetch leaves, all of which have to be there for Darner to take the folder (`nvidia_files.rs` and
/// `fsr_files.rs` of its `render`, `FETCHED`): a fetch that was cut leaves some, and is asked for again.
/// (Ray Reconstruction's is ours to ask for: a fetch from before Darner fetched it lacks it.)
const FETCHED_NVIDIA: [&str; 9] = ["sl.interposer.dll", "sl.common.dll", "sl.dlss.dll", "sl.dlss_g.dll", "sl.reflex.dll", "sl.pcl.dll", "nvngx_dlss.dll", "nvngx_dlssg.dll", "nvngx_dlssd.dll"];
const FETCHED_AMD: [&str; 3] = ["amd_fidelityfx_loader_dx12.dll", "amd_fidelityfx_upscaler_dx12.dll", "amd_fidelityfx_framegeneration_dx12.dll"];

fn whole(folder: &Path, files: &[&str]) -> bool {
    files.iter().all(|f| folder.join(f).is_file())
}

/// Where the launcher puts NVIDIA's files of the Classic versions for Native (`nvfiles::lend`), apart from any the player
/// put beside it.
fn lent(home: &Home) -> PathBuf {
    dir(home).join("nvidia")
}

/// Has them there, with the DLSS 5 model of this card, before a start and before a Classic version is removed.
pub fn lend(home: &Home, pc: &Pc) {
    if let Some(card) = pc.card.as_ref().filter(|c| c.vendor == crate::gpu::NVIDIA && installed(home).is_some()) {
        crate::nvfiles::lend(home, &lent(home), card.arch);
    }
}

/// Ray Reconstruction is on in a new install on an RTX card that has its file, as in Classic: the one line of Native's own
/// settings, while there is no such file. What it lacks Native has at its default, and the player's file is never touched.
fn first_settings(home: &Home, pc: &Pc) {
    let file = save_places(home).1.join("settings.ini");
    if pc.card.as_ref().is_some_and(|c| c.arch.rtx()) && lent(home).join("dlss").join("nvngx_dlssd.dll").is_file() && !file.exists() {
        let _ = home::write_atomic(&file, b"[picture]\nray_reconstruction = on\n");
    }
}

/// NVIDIA's files that this launcher has (Streamline 2.14.16, the release Darner fetches itself), lent or in a Classic
/// version: the folder of the DLSS models and Streamline's.
fn nvidia_files(home: &Home) -> Option<(PathBuf, Option<PathBuf>)> {
    std::iter::once(lent(home)).chain(engine::installed(home).into_iter().map(|i| home.versions().join(i.tag))).find(|v| v.join("dlss").join("nvngx_dlss.dll").is_file()).map(|v| {
        let streamline = v.join("streamline");
        // Darner takes a named folder only whole (`render/streamline.rs`): one with a part missing turns frame
        // generation off instead of looking further.
        let whole = ["sl.interposer.dll", "sl.common.dll", "sl.dlss_g.dll", "sl.reflex.dll", "sl.pcl.dll", "nvngx_dlssg.dll"].iter().all(|f| streamline.join(f).is_file());
        (v.join("dlss"), whole.then_some(streamline))
    })
}

/// The start of Native with the player's choices. A start without a console cannot be asked whether NVIDIA's files
/// may be fetched, so Darner only says that they are missing: it is given those this launcher has.
pub fn plan(home: &Home, cfg: &Config, pc: &Pc) -> Result<Start, String> {
    let note = usable(home)?;
    let game = Path::new(&cfg.game_dir).join(GAME_EXE);
    if !home::game_folder_ok(Path::new(&cfg.game_dir)) {
        return Err("native:no_game".into());
    }
    let console = engine::picture_of(&cfg.picture).map_or("", |p| p.0);
    let mut args = vec!["run".to_string(), game.display().to_string()];
    if !console.is_empty() {
        args.extend(["--console".to_string(), console.to_string()]);
    }
    let dhome = darner_home(home);
    let mut env = BTreeMap::new();
    env.insert("DARNER_HOME".to_string(), dhome.display().to_string());
    env.insert("DARNER_GAME_DIR".to_string(), cfg.game_dir.clone());
    // Named, so that the cache folder a Darner of the player's own chose (`%LOCALAPPDATA%\darner\folders.txt`) is not ours.
    env.insert("DARNER_CACHE_DIR".to_string(), dhome.join("cache-next").display().to_string());
    // This launcher says when there is a newer one.
    env.insert("DARNER_UPDATE_CHECK".to_string(), "0".to_string());
    // And shows the work before the game itself: Native opens no window of its own for it, and takes "play now" and
    // "leave" by two files instead of its buttons (`play`).
    env.insert("DARNER_PRELOAD_WINDOW".to_string(), "0".to_string());
    // The folder of the Mods page. Named, so that the mods of a Darner of the player's own (`%LOCALAPPDATA%\darner\mods`)
    // are not loaded too, which that page does not show.
    env.insert("DARNER_MODS_DIR".to_string(), home.mods().display().to_string());
    if !cfg.lang.is_empty() {
        env.insert("DARNER_LANGUAGE".to_string(), cfg.lang.clone());
    }
    // Without a choice nothing is said, and Native's own menu decides. Both are said with one: what that menu kept would be
    // added to a choice said by half, and leave neither the keyboard nor the controller.
    let (keys, no_pads) = match cfg.native_controls.as_str() { "keys" => ("1", "1"), "pad" => ("0", "0"), _ => ("", "") };
    if !keys.is_empty() {
        env.insert("DARNER_MNK".to_string(), keys.to_string());
        env.insert("DARNER_NO_PADS".to_string(), no_pads.to_string());
    }
    let fetched = whole(&dhome.join("nvidia-sdk").join("Streamline").join("bin").join("x64"), &FETCHED_NVIDIA);
    if pc.card.as_ref().is_some_and(|c| c.vendor == crate::gpu::NVIDIA) {
        // (Those lent go before a fetch: they have the DLSS 5 model too.)
        if let Some((models, streamline)) = nvidia_files(home).filter(|(models, _)| !fetched || models.starts_with(lent(home))) {
            env.insert("DARNER_DLSS_PATH".to_string(), models.display().to_string());
            if let Some(streamline) = streamline {
                env.insert("DARNER_STREAMLINE_DIR".to_string(), streamline.display().to_string());
            }
        }
    }
    let mut settings = BTreeMap::new();
    settings.insert("engine".to_string(), NATIVE.to_string());
    if !console.is_empty() {
        settings.insert("console".to_string(), console.to_string());
    }
    Ok(Start {
        root: dir(home),
        exe: starter(home),
        tag: format!("native-{}", if note.version.is_empty() { "local" } else { &note.version }),
        exe_sha256: note.exe_sha256,
        console,
        picture: cfg.picture.clone(),
        env,
        args,
        cache: dhome.join("cache-next"),
        settings,
        ..Start::default()
    })
}

/// Microsoft's Direct3D runtime beside Darner's program, where its build carries none and none is there: the one a
/// Classic version has (Darner takes it only if it is the version its game's program asks Windows for).
fn runtime(home: &Home) {
    let to = dir(home).join("D3D12").join("D3D12Core.dll");
    let from = || engine::installed(home).into_iter().map(|i| home.versions().join(i.tag).join("D3D12").join("D3D12Core.dll")).find(|f| f.is_file());
    if let Some(from) = from().filter(|_| !to.is_file()) {
        let _ = std::fs::create_dir_all(dir(home).join("D3D12")).and_then(|()| std::fs::copy(from, &to));
    }
}

/// Whether a start would first make the game's programs from the player's files (the long work of a first start).
pub fn first_start(home: &Home) -> bool {
    let made = dir(home).join(NATIVE);
    // (A pack Darner found damaged is made again.)
    !made.join("render.pack").is_file() || made.join("render.pack.damaged").is_file()
}

fn spawn(start: &Start, log: &Path) -> Result<Child, String> {
    use std::os::windows::process::CommandExt;
    let file = |p: PathBuf| std::fs::File::create(p).map_err(|e| format!("log: {e}"));
    let mut c = Command::new(&start.exe);
    for (k, _) in std::env::vars_os() {
        let name = k.to_string_lossy().to_ascii_uppercase();
        if ["DARNER_", "HUSTLER_", "POLKA_"].iter().any(|p| name.starts_with(p)) {
            c.env_remove(&k);
        }
    }
    c.args(&start.args)
        .current_dir(&start.root)
        .envs(&start.env)
        .stdin(Stdio::null())
        .stdout(file(engine::with_end(log, ".stdout.log"))?)
        .stderr(file(log.to_path_buf())?)
        .creation_flags(CREATE_NO_WINDOW);
    c.spawn().map_err(|e| format!("native:start_failed:{STARTER}: {e}"))
}

/// How far the work before the game is, in a line Darner prints for its own window:
/// `step <step> <steps> <label> <done> <total>[ <made> <of>]` (`apps/darner/src/preload_ui.rs`, `step_line`). `done` of
/// `total` is by what the work costs; the pipelines made and to make follow where it compiles some. The second answer
/// is that work by its cost, which the step's pace is measured by ([`Pace`]).
fn step_of(line: &str) -> Option<(Progress, (u64, u64))> {
    let words: Vec<&str> = line.trim().strip_prefix("step ")?.split(' ').collect();
    let number = |at: usize| words.get(at)?.parse::<u64>().ok();
    let (part, parts, done, total) = (number(0)?, number(1)?, number(3)?, number(4)?);
    let stage = match *words.get(2)? {
        "native.step.programs" => "native_programs",
        "preload.step.build" => "native_pipelines",
        _ => return None,
    };
    let percent = (total > 0).then(|| done.min(total) as f64 * 100.0 / total as f64);
    let (made, of) = number(5).zip(number(6)).filter(|(made, of)| made <= of).unwrap_or((0, 0));
    let small = |n: u64| n.min(255) as u8;
    Some((Progress { state: "preparing", stage, part: small(part), parts: small(parts), done: made, total: of, percent, engine: NATIVE, ..Progress::default() }, (done.min(total), total)))
}

/// The pace of the step Darner is at, measured by its own lines since it began (`rate.rs`): the work by what it costs
/// says how long the step still takes, the things it counts how many are made a second. Each step is timed alone and
/// from nothing: the next one is work of another kind, and its time is not this one's.
struct Pace {
    step: (u8, &'static str),
    cost: Rate,
    made: Rate,
}

impl Pace {
    fn new() -> Pace {
        let rate = || Rate::new(Duration::from_secs(60), Duration::from_secs(5));
        Pace { step: (0, ""), cost: rate(), made: rate() }
    }

    /// What a line said, with what was measured of its step up to `at`.
    fn of(&mut self, at: Duration, said: &Progress, cost: (u64, u64)) -> Progress {
        if self.step != (said.part, said.stage) {
            *self = Pace { step: (said.part, said.stage), ..Pace::new() };
        }
        self.cost.look(at, cost.0);
        self.made.look(at, said.done);
        Progress { eta_s: self.cost.left(cost.1), rate: self.made.per_second().filter(|_| said.total > 0), ..said.clone() }
    }
}

/// "Play now", asked by the window while Native compiles pipelines before the game.
static PLAY_NOW: AtomicBool = AtomicBool::new(false);

/// Has the start that is going on leave the rest of its pipelines for after the game and begin it ([`play`]).
pub fn play_now() {
    PLAY_NOW.store(true, Ordering::SeqCst);
}

/// Where Darner's start says its own log is (`log            <file>`): the game's is beside it, `<name>-native.log`.
fn game_log_of(line: &str) -> Option<PathBuf> {
    let at = PathBuf::from(line.strip_prefix("log ")?.trim());
    let stem = at.file_stem()?.to_string_lossy().into_owned();
    (at.is_absolute() && at.extension().is_some_and(|e| e == "log")).then(|| at.with_file_name(format!("{stem}-native.log")))
}

/// Why a start did not come to the game: the last of what Darner said, in its own words. During `run` it writes
/// everything to its standard output (`apps/darner/src/play_log.rs`); a failed preparation says `failed: <why>`.
fn why(log: &Path) -> String {
    let read = |at: &Path| std::fs::read(at).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    let text = format!("{}\n{}", read(log), read(&engine::with_end(log, ".stdout.log")));
    let failed = text.lines().rev().find_map(|l| l.trim().strip_prefix("failed: ")).map(str::to_string);
    let mut last: Vec<&str> = text.lines().rev().map(str::trim).filter(|l| !l.is_empty()).take(4).collect();
    last.reverse();
    let mut said = ours(&failed.unwrap_or_else(|| last.join(" ")));
    if let Some((at, _)) = said.char_indices().nth(600) {
        said.truncate(at);
    }
    said
}

/// What Native says, as the player reads it: the program has our name, whatever a line of its own still calls it or
/// a file of it. Its switches (`DARNER_*`) keep theirs: they are what one sets. The log keeps its own words.
fn ours(said: &str) -> String {
    const NAME: &str = "darner";
    let mut out = String::with_capacity(said.len());
    let mut from = 0;
    for (at, _) in said.to_ascii_lowercase().match_indices(NAME) {
        let (word, rest) = (&said[at..at + NAME.len()], &said[at + NAME.len()..]);
        out.push_str(&said[from..at]);
        out.push_str(match word {
            "DARNER" if rest.starts_with('_') => word,
            "DARNER" => "SUSPECT NATIVE",
            "darner" => "suspect-native",
            _ => "Suspect Native",
        });
        from = at + NAME.len();
    }
    out + &said[from..]
}

/// The game among the running programs: one from the game's program that no helper of Darner's started. `has` says
/// whether a process is from a file. `starter` is the start we follow, whose own child the game is; the pipelines are
/// compiled by that same program of the game, started by a helper (`suspect-native.exe native-prepare` before the game,
/// `native-later` behind it), and a game that starts itself again is its own child. One of an install from before
/// the programs had this name is told the same way, by the name it has in the same folders.
fn game_among(all: &[Running], has: &dyn Fn(u32, &Path) -> bool, program: &Path, helper: &Path, starter: Option<u32>) -> Option<u32> {
    let from = |p: &Running, file: &Path| named(p) && has(p.id, &file.with_file_name(&p.name));
    all.iter()
        .filter(|p| from(p, program))
        .find(|p| Some(p.parent) == starter || !all.iter().any(|q| q.id == p.parent && from(q, helper)))
        .map(|p| p.id)
}

/// A running program with a name Native's programs have, or had.
fn named(p: &Running) -> bool {
    p.name == STARTER || STARTER_BEFORE.contains(&p.name.as_str())
}

fn same_file(a: &Path, b: &Path) -> bool {
    // Windows names a running program by its real place, behind any junction on the way to our folder.
    let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf()).to_string_lossy().trim_start_matches(r"\\?\").replace('/', "\\").to_ascii_lowercase();
    real(a) == real(b)
}

/// A hold of a running process that is not our child: until it ends, and its exit code.
struct Held(windows::Win32::Foundation::HANDLE);

impl Held {
    fn of(id: u32) -> Option<Held> {
        use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE};
        // SAFETY: a plain call; the handle is closed when this is dropped.
        unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE, false, id) }.ok().map(Held)
    }

    fn file(&self) -> Option<PathBuf> {
        use windows::Win32::System::Threading::{QueryFullProcessImageNameW, PROCESS_NAME_WIN32};
        let (mut name, mut len) = ([0u16; 1024], 1024u32);
        // SAFETY: our handle, and a buffer as long as said.
        unsafe { QueryFullProcessImageNameW(self.0, PROCESS_NAME_WIN32, windows::core::PWSTR(name.as_mut_ptr()), &mut len) }.ok()?;
        Some(PathBuf::from(String::from_utf16_lossy(&name[..len as usize])))
    }

    fn ended(&self, wait_ms: u32) -> Option<u32> {
        use windows::Win32::Foundation::WAIT_OBJECT_0;
        use windows::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject};
        let mut code = 0u32;
        // SAFETY: our handle, and a number to write to.
        unsafe { (WaitForSingleObject(self.0, wait_ms) == WAIT_OBJECT_0).then(|| GetExitCodeProcess(self.0, &mut code).map(|()| code).unwrap_or(u32::MAX)) }
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        // SAFETY: ours, once.
        unsafe {
            let _ = windows::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

fn has_file(id: u32, file: &Path) -> bool {
    Held::of(id).and_then(|p| p.file()).is_some_and(|f| same_file(&f, file))
}

/// The running game of Native, held: it may end between the look and the hold, and then it is not there.
fn game(home: &Home, starter_id: Option<u32>) -> Option<Held> {
    let (program, helper) = (program(home), starter(home));
    let id = game_among(&engine::processes(), &has_file, &program, &helper, starter_id)?;
    Held::of(id).filter(|held| held.file().is_some_and(|f| same_file(&f, &program)))
}

/// Whether Native's game is open (this launcher may have been closed and opened again meanwhile).
pub fn running() -> bool {
    Home::find().is_ok_and(|home| running_among(&home, &engine::processes()))
}

pub(crate) fn running_among(home: &Home, all: &[Running]) -> bool {
    all.iter().any(named) && game_among(all, &has_file, &program(home), &starter(home), None).is_some()
}

/// Whether Darner is making pipelines behind a game that was closed: its helper (`suspect-native.exe native-later`) is still
/// there while no start of ours is. The next start stops it itself. (Its lock file is not tried: a hold of ours, however
/// short, would make a helper that starts just then believe another one has the work.)
pub fn compiling(home: &Home) -> bool {
    // (Also the helper of a program from before it had this name, which holds that file until it ends.)
    engine::processes().iter().any(|p| named(p) && has_file(p.id, &dir(home).join(&p.name)))
}

/// Has that work behind a closed game stop, before the other engine's game starts on the same card: by Darner's own
/// sign for it (`native\preparing.stop`, `apps/darner/src/native/prepare.rs`), which ends its compiler within seconds.
/// What is made is kept, and the next start of Native goes on from there.
pub fn stop_later(home: &Home) {
    if !compiling(home) {
        return;
    }
    let stop = dir(home).join(NATIVE).join("preparing.stop");
    if std::fs::write(&stop, b"").is_ok() {
        let began = Instant::now();
        while compiling(home) && began.elapsed() < Duration::from_secs(20) {
            std::thread::sleep(Duration::from_millis(250));
        }
        let _ = std::fs::remove_file(&stop);
    }
}

/// NVIDIA's and AMD's own files, which are no part of Darner: whether each is where a start finds it.
#[derive(Serialize, Clone, Debug, Default, PartialEq)]
pub struct Files {
    pub dlss: bool,
    pub fsr: bool,
    /// The DLSS 5 model, which no fetch brings: here, or in a Classic version that lends it at the next start.
    pub model: bool,
}

pub fn files(home: &Home, arch: Arch) -> Files {
    let dhome = darner_home(home);
    let beside = |folder: &str, file: &str| dir(home).join(folder).join(file).is_file();
    Files {
        dlss: whole(&dhome.join("nvidia-sdk").join("Streamline").join("bin").join("x64"), &FETCHED_NVIDIA) || beside("dlss", "nvngx_dlss.dll") || nvidia_files(home).is_some(),
        fsr: whole(&dhome.join("amd-fidelityfx"), &FETCHED_AMD) || beside("fsr", FETCHED_AMD[0]),
        model: [dir(home), lent(home)].iter().any(|d| d.join("dlss").join(crate::nvfiles::NEURAL_MODEL).is_file()) || engine::installed(home).iter().any(|i| crate::nvfiles::has_model_for(&home.versions().join(&i.tag), arch)),
    }
}

/// Has Darner fetch NVIDIA's ("dlss") or AMD's ("fsr") files from their makers' own GitHub, with its checks (NVIDIA's
/// signature, the SHA-256 of AMD's tested copies): `suspect-native.exe get-dlss` / `get-fsr`. A start from a launcher cannot
/// ask for them itself. Blocking; Cancel ends it.
pub fn fetch(home: &Home, what: &str, arch: Arch) -> Result<Files, String> {
    let command = match what {
        "dlss" => "get-dlss",
        "fsr" => "get-fsr",
        _ => return Err("native:unknown_files".into()),
    };
    let _busy = engine::Busy::take()?;
    let _ = engine::cancelled();
    let note = usable(home)?;
    for folder in [home.logs(), darner_home(home)] {
        std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    }
    let log = home.logs().join(engine::log_name("native-files.log"));
    let env = BTreeMap::from([("DARNER_HOME".to_string(), darner_home(home).display().to_string())]);
    let start = Start { root: dir(home), exe: starter(home), exe_sha256: note.exe_sha256, env, args: vec![command.to_string()], ..Start::default() };
    let mut child = spawn(&start, &log)?;
    let status = loop {
        std::thread::sleep(Duration::from_millis(300));
        if engine::cancelled() {
            end_tree(child.id());
            let _ = child.kill();
            let _ = child.wait();
            return Err("cancelled".into());
        }
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            break status;
        }
    };
    if !status.success() {
        return Err(format!("native:fetch_failed:{}", why(&log)));
    }
    Ok(files(home, arch))
}

// ---- the saved games of Classic ----

fn has_entries(folder: &Path) -> bool {
    std::fs::read_dir(folder).is_ok_and(|mut all| all.next().is_some())
}

/// Classic's saved games and Native's place for them. Both engines keep the title's own save container in the same
/// layout (`<data>\<title>\saves` and `storage`), which is how Darner's guide has saves of other ports brought over.
fn save_places(home: &Home) -> (PathBuf, PathBuf) {
    (home.data().join(engine::TITLE), darner_home(home).join("data").join(engine::TITLE))
}

/// Whether Classic has saved games and Native none yet: only then can they be brought over.
pub fn saves_to_bring(home: &Home) -> bool {
    let (from, to) = save_places(home);
    has_entries(&from.join("saves")) && !has_entries(&to.join("saves"))
}

/// Copies Classic's saved games to Native, which has none yet. Classic's are only read and stay as they are; nothing of
/// Native's is written over, because there is nothing there. Only when the player asks.
pub fn bring_saves(home: &Home) -> Result<(), String> {
    if engine::busy() || !engine::running_game().is_empty() {
        return Err("running".into());
    }
    if !saves_to_bring(home) {
        return Err("native:no_saves_to_bring".into());
    }
    let (from, to) = save_places(home);
    // Whole or not at all: beside its place first.
    let part = to.with_extension("bringing");
    let _ = std::fs::remove_dir_all(&part);
    let copied = ["saves", "storage"].iter().filter(|name| from.join(name).is_dir() && !has_entries(&to.join(name))).try_for_each(|name| crate::update::copy_tree(&from.join(name), &part.join(name)));
    let placed = copied.and_then(|()| {
        std::fs::create_dir_all(&to).map_err(|e| e.to_string())?;
        ["saves", "storage"].iter().filter(|name| part.join(name).is_dir()).try_for_each(|name| {
            let _ = std::fs::remove_dir(to.join(name));
            std::fs::rename(part.join(name), to.join(name)).map_err(|e| e.to_string())
        })
    });
    let _ = std::fs::remove_dir_all(&part);
    placed
}

fn end_tree(id: u32) {
    use std::os::windows::process::CommandExt;
    let _ = Command::new("taskkill").args(["/PID", &id.to_string(), "/T", "/F"]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).creation_flags(CREATE_NO_WINDOW).status();
}

/// Starts Native and stays until the game is closed. Blocking. Cancel ends the work before the game (what was made is
/// kept, and the next start goes on there), never the game.
pub fn play(home: &Home, start: &Start, say: &dyn Fn(Progress)) -> Result<(Ended, Duration), String> {
    let _mods = crate::mods::hold(home, false)?;
    let _busy = engine::Busy::take()?;
    if !engine::running_game().is_empty() {
        return Err("running".into());
    }
    // (A cancel asked of something before this start is not for it.)
    let _ = engine::cancelled();
    for folder in [home.logs(), darner_home(home)] {
        std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    }
    runtime(home);
    let log = home.logs().join(engine::log_name("native.log"));
    let launch = serde_json::json!({ "Engine": NATIVE, "Version": start.tag, "Console": start.console, "Picture": start.picture, "Settings": start.settings });
    home::write_atomic(&engine::with_end(&log, ".launch.json"), launch.to_string().as_bytes())?;
    say(Progress { state: "preparing", stage: "native_files", engine: NATIVE, ..Progress::default() });
    let mut child = spawn(start, &log)?;
    let out = engine::with_end(&log, ".stdout.log");
    let (mut read, mut held, mut game_log, mut began, mut last) = (0u64, None::<Held>, None::<PathBuf>, None::<Instant>, None::<Progress>);
    // The step Darner is at by its last line, and that step's pace since this start follows it.
    let (since, mut step, mut pace) = (Instant::now(), None::<(Progress, (u64, u64))>, Pace::new());
    // Native shows no window of its own (`plan`): its two buttons are these files, which it reads while a step works.
    let sign = |name: &str| dir(home).join(NATIVE).join(name);
    PLAY_NOW.store(false, Ordering::SeqCst);
    let status = loop {
        std::thread::sleep(Duration::from_millis(300));
        for line in engine::new_lines(&out, &mut read) {
            game_log = game_log.or_else(|| game_log_of(&line));
            // (`steps done`: the work is over and the game on its way.)
            step = if line.trim() == "steps done" { None } else { step_of(&line).or(step) };
        }
        // At every look while a step works, new line or not: one that stands still loses its pace.
        let now = step.as_ref().filter(|_| held.is_none()).map(|(said, cost)| pace.of(since.elapsed(), said, *cost));
        if let Some(now) = now.filter(|now| last.as_ref() != Some(now)) {
            last = Some(now.clone());
            say(now);
        }
        if held.is_none() {
            held = game(home, Some(child.id()));
            if held.is_some() {
                began = Some(Instant::now());
                say(Progress { state: "running", engine: NATIVE, ..Progress::default() });
            }
        }
        // "Play now": Native takes it while it compiles pipelines, once it has said a line of that step, and at no other time.
        if PLAY_NOW.swap(false, Ordering::SeqCst) && held.is_none() && step.as_ref().is_some_and(|(said, _)| said.stage == "native_pipelines") {
            let _ = std::fs::write(sign("preload.play"), b"");
        }
        if engine::cancelled() && held.is_none() {
            // Its own way out first, which it takes within moments while a step works; then the end of its tree, as
            // ever, between two steps or before the first. What was made is kept either way.
            let asked = step.is_some() && std::fs::write(sign("preload.quit"), b"").is_ok();
            let until = Instant::now() + Duration::from_secs(3);
            while asked && Instant::now() < until && child.try_wait().is_ok_and(|ended| ended.is_none()) {
                std::thread::sleep(Duration::from_millis(100));
            }
            end_tree(child.id());
            let _ = child.kill();
            let _ = child.wait();
            let _ = std::fs::remove_file(sign("preload.quit"));
            return Err("cancelled".into());
        }
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            break status;
        }
    };
    // (It may have come and gone between two looks.)
    let held = held.or_else(|| game(home, None));
    let Some(mut held) = held else {
        // Darner ended well without a game: the player closed its window or said no to its question.
        return Err(if status.success() { "cancelled".into() } else { format!("native:start_failed:{}", why(&log)) });
    };
    if began.is_none() {
        say(Progress { state: "running", engine: NATIVE, ..Progress::default() });
    }
    let began = began.unwrap_or_else(Instant::now);
    let code = loop {
        let code = held.ended(u32::MAX).unwrap_or(u32::MAX);
        let since = Instant::now();
        let again = std::iter::from_fn(|| (since.elapsed() < AGAIN).then(|| std::thread::sleep(Duration::from_millis(250)))).find_map(|()| game(home, None));
        match again {
            Some(next) => held = next,
            None => break code,
        }
    };
    let played = began.elapsed();
    // (By what Native itself said: the game's log goes into the same file below.)
    let early = (!status.success() && played < Duration::from_secs(20)).then(|| why(&log));
    // The game's own log, beside ours: the reports and the session read it there.
    // (A game that started itself again wrote `<name>-again<N>.log` beside it.)
    let logs = game_log.into_iter().flat_map(|at| {
        // (`<its log's name>-again<N>.log`: `native/.../system/ending.rs`, `next_log`.)
        let stem = at.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let again = (2..=9).map(|n| at.with_file_name(format!("{stem}-again{n}.log"))).take_while(|f| f.is_file()).collect::<Vec<_>>();
        std::iter::once(at).chain(again)
    });
    for text in logs.filter_map(|at| std::fs::read(at).ok()) {
        let _ = std::fs::OpenOptions::new().append(true).open(&log).and_then(|mut f| std::io::Write::write_all(&mut f, &text));
    }
    // One that ended at once has its log too: the Mods page says from it which mod loaded and which did not.
    if let Some(why) = early {
        return Err(format!("native:ended_early:{why}"));
    }
    let note = serde_json::json!({ "ExitCode": code as i32, "ExitCodeHex": format!("0x{code:08X}"), "Ended": home::now() });
    let _ = home::write_atomic(&engine::with_end(&log, ".exit.json"), note.to_string().as_bytes());
    Ok((Ended { log, code, frames: None, dred: false }, played))
}

/// For this run alone: none of the folders of mods is read.
fn without_mods(start: &mut Start) {
    start.env.insert("DARNER_NO_MODS".into(), "1".into());
    start.settings.insert("clean".into(), "1".into());
}

/// One whole run of Native: start, wait and note. `bare`: without the player's mods.
pub fn run(home: &Home, cfg: &Config, pc: &Pc, bare: bool, say: &dyn Fn(Progress)) -> Result<crate::sessions::Session, String> {
    let fits = verdict(pc);
    if fits != "ok" {
        return Err(format!("native:gpu:{fits}"));
    }
    lend(home, pc);
    first_settings(home, pc);
    let mut start = plan(home, cfg, pc)?;
    if bare {
        without_mods(&mut start);
    }
    let (ended, played) = play(home, &start, say)?;
    let mut summary = crate::logscan::scan_file(&ended.log).unwrap_or_default();
    if summary.minutes == 0.0 {
        summary.minutes = (played.as_secs_f64() / 6.0).round() / 10.0;
    }
    let card = pc.card_for(true).cloned().unwrap_or_default();
    crate::sessions::add(
        home,
        crate::sessions::Session {
            id: home::now(),
            engine: start.tag.clone(),
            exe_sha256: start.exe_sha256.clone(),
            gpu: card.name,
            driver: card.driver,
            log: ended.log.file_name().unwrap_or_default().to_string_lossy().into_owned(),
            outcome: engine::outcome(ended.code, summary.device_lost).into(),
            exit_code: ended.code,
            settings: start.settings.clone(),
            summary,
            ..Default::default()
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(name: &str, id: u32, parent: u32) -> Running {
        Running { name: name.into(), id, parent }
    }

    #[test]
    fn the_steps_darner_prints_are_the_progress() {
        let (p, cost) = step_of("step 2 2 preload.step.build 250 1000 40 160").unwrap();
        assert_eq!((p.state, p.stage, p.done, p.total, p.percent, p.engine), ("preparing", "native_pipelines", 40, 160, Some(25.0), NATIVE));
        assert_eq!((p.part, p.parts, cost, p.eta_s, p.rate), (2, 2, (250, 1000), None, None), "a line alone says no pace");
        let (p, cost) = step_of("step 1 2 native.step.programs 3 4\r").unwrap();
        assert_eq!((p.stage, p.part, p.parts, p.done, p.total, p.percent, cost), ("native_programs", 1, 2, 0, 0, Some(75.0), (3, 4)));
        assert_eq!(step_of("step 1 1 preload.step.build 0 0").unwrap().0.percent, None);
        assert_eq!(step_of("step 1 1 something.else 1 2"), None);
        assert_eq!(step_of("native         wrote darner_native.dll"), None);
        assert_eq!(step_of("steps done"), None);
    }

    /// The time left is of the step that is going on, by its own pace: nothing is said until that was measured, and
    /// nothing of one step is carried to the next, which is work of another kind.
    #[test]
    fn each_step_is_timed_alone_and_only_once_it_was_measured() {
        let at = |ms: u64| Duration::from_millis(ms);
        let mut pace = Pace::new();
        // The game's programs, ten of a thousand by cost each second: nothing in the first five seconds of it.
        let programs = |pace: &mut Pace, ms: u64| {
            let (said, cost) = step_of(&format!("step 1 2 native.step.programs {} 1000", ms / 100)).unwrap();
            pace.of(at(ms), &said, cost)
        };
        for ms in (0..4800).step_by(300) {
            let p = programs(&mut pace, ms);
            assert_eq!((p.eta_s, p.rate, p.part, p.parts), (None, None, 1, 2), "{ms} ms");
        }
        let p = (4800..=30_000).step_by(300).map(|ms| programs(&mut pace, ms)).last().unwrap();
        assert_eq!((p.percent, p.eta_s, p.rate), (Some(30.0), Some(70), None), "it counts nothing: no things a second");
        // The pipelines begin, ten times slower by cost: their time left starts from nothing, not from the pace before.
        let pipelines = |pace: &mut Pace, ms: u64| {
            let made = (ms - 30_300) / 250;
            let (said, cost) = step_of(&format!("step 2 2 preload.step.build {} 100000 {made} 2000", (ms - 30_300) / 10)).unwrap();
            pace.of(at(ms), &said, cost)
        };
        for ms in (30_300..35_100).step_by(300) {
            let p = pipelines(&mut pace, ms);
            assert_eq!((p.eta_s, p.rate, p.stage), (None, None, "native_pipelines"), "{ms} ms");
        }
        let p = (35_100..=60_300).step_by(300).map(|ms| pipelines(&mut pace, ms)).last().unwrap();
        assert_eq!((p.done, p.total, p.eta_s, p.rate), (120, 2000, Some(970), Some(4.0)));
        // It stands still for longer than what is measured over: no time left that grows by itself.
        let still = (60_600..=125_000).step_by(300).map(|ms| pace.of(at(ms), &p, (3000, 100_000))).last().unwrap();
        assert_eq!((still.eta_s, still.rate, still.done), (None, None, 120));
    }

    /// Both names of Native's own log: its present one and the one from before it had our name.
    #[test]
    fn the_games_log_is_beside_darners() {
        assert_eq!(game_log_of(r"log            C:\d\logs\suspect-native-play-20261226-200000-12.log"), Some(PathBuf::from(r"C:\d\logs\suspect-native-play-20261226-200000-12-native.log")));
        assert_eq!(game_log_of(r"log            C:\d\logs\darner-play-20261225-200000-12.log"), Some(PathBuf::from(r"C:\d\logs\darner-play-20261225-200000-12-native.log")));
        assert_eq!(game_log_of("log            no play log: off (DARNER_PLAY_LOG=0)"), None);
        assert_eq!(game_log_of("native         C:\\d\\native\\suspect-native.exe"), None);
    }

    /// "Darner" is in the credits and nowhere else the player reads: not in what is shown of a start that failed,
    /// whatever Native itself wrote. This fails if one of those messages names it.
    #[test]
    fn what_the_player_reads_of_a_failed_start_does_not_name_darner() {
        let named = |text: &str| text.replace("DARNER_", "").to_ascii_lowercase().contains("darner");
        assert_eq!(ours("Darner could not start darner.exe: DARNER says DARNER_HOME is no folder (darner)"), "Suspect Native could not start suspect-native.exe: SUSPECT NATIVE says DARNER_HOME is no folder (suspect-native)");
        assert_eq!(ours("nothing of it, ñ and all"), "nothing of it, ñ and all");
        let s = crate::home::scratch::Scratch::new("native-why");
        let log = s.0.root.join("1-native.log");
        let said = |err: &str, out: &str| {
            std::fs::write(&log, err).unwrap();
            std::fs::write(engine::with_end(&log, ".stdout.log"), out).unwrap();
            why(&log)
        };
        let failed = said("", "log            C:\\d\\logs\\darner-play-1.log\nstep 1 2 native.step.programs 1 4\nfailed: Darner could not write darner_native.dll (DARNER_CACHE_DIR)\n");
        assert_eq!(failed, "Suspect Native could not write suspect-native_native.dll (DARNER_CACHE_DIR)");
        let last = said("thread 'main' panicked at apps\\darner\\src\\main.rs:1\n", "Darner 3.0.0\nlog            C:\\Users\\p\\AppData\\Local\\darner\\logs\\darner-play-1.log\n");
        assert!(last.contains("panicked") && last.contains("3.0.0"), "{last}");
        let long = said("", &format!("failed: {}", "Darner ".repeat(200)));
        assert_eq!(long.chars().count(), 600);
        // The three messages of this file that carry Native's own words, and the one that carries its program's name.
        for message in [format!("native:start_failed:{failed}"), format!("native:ended_early:{last}"), format!("native:fetch_failed:{long}"), format!("native:start_failed:{STARTER}: denied")] {
            assert!(!named(&message), "{message}");
        }
        assert!(named("Darner") && named("native\\darner.exe") && !named("DARNER_HOME"), "the test's own look");
    }

    /// An install from before the program had our name is there, and old: no start runs it, the same download as any
    /// update replaces it, and what the player has in `home\` and what was made stay.
    #[test]
    fn an_install_from_before_our_name_is_replaced_and_keeps_the_players_own() {
        STARTER_BEFORE.iter().for_each(|before| replaced_from(before));
    }

    fn replaced_from(before: &str) {
        let s = crate::home::scratch::Scratch::new(&format!("native-before-{}", before.len()));
        let home = &s.0;
        let game = home.root.join("game");
        std::fs::create_dir_all(&game).unwrap();
        std::fs::write(game.join(GAME_EXE), b"").unwrap();
        let cfg = Config { game_dir: game.display().to_string(), ..Config::default() };
        let (root, made, own) = (dir(home), dir(home).join(NATIVE), darner_home(home));
        for folder in [&made, &own.join("data").join(engine::TITLE).join("saves"), &own.join("cache-next"), &own.join("logs")] {
            std::fs::create_dir_all(folder).unwrap();
        }
        let kept = [own.join("data").join(engine::TITLE).join("saves").join("manifest"), own.join("cache-next").join("pipelines.bin"), own.join("logs").join("darner-play-1.log"), made.join("render.pack")];
        kept.iter().for_each(|file| std::fs::write(file, b"the player's").unwrap());
        std::fs::write(root.join(before), b"MZ before").unwrap();
        std::fs::write(made.join(before), b"MZ its game").unwrap();
        std::fs::write(root.join(NOTE), br#"{"version":"v2026.12.25.01","exe_sha256":"aa","installed":7}"#).unwrap();

        let there = installed(home).expect("installed, not absent");
        assert_eq!((there.version.as_str(), there.exe_sha256.as_str(), there.old), ("v2026.12.25.01", "aa", true));
        let native = engines(home, &cfg, &Pc::default()).native;
        assert!(native.installed && native.old && native.version == "v2026.12.25.01", "{native:?}");
        assert_eq!(plan(home, &cfg, &Pc::default()).unwrap_err(), "native:old_engine");
        assert!(!first_start(home), "what it made is still there");

        let from = home.root.join("built.exe");
        std::fs::write(&from, b"MZ ours").unwrap();
        let note = install(home, &from, "v3.0.0").unwrap();
        assert_eq!(installed(home), Some(note.clone()));
        assert!(!note.old && !engines(home, &cfg, &Pc::default()).native.old);
        assert!(!serde_json::to_string(&note).unwrap().contains("old"), "never written down");
        assert!(!root.join(before).exists() && !made.join(before).exists(), "the programs of before are gone");
        let programs = |dir: &Path| std::fs::read_dir(dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.ends_with(".exe")).collect::<Vec<_>>();
        assert_eq!((programs(&root), programs(&made)), (vec![STARTER.to_string()], Vec::<String>::new()), "and only the one with our name is left");
        assert_eq!(std::fs::read(starter(home)).unwrap(), b"MZ ours");
        for file in &kept {
            assert_eq!(std::fs::read(file).unwrap(), b"the player's", "{}", file.display());
        }
        assert_eq!(plan(home, &cfg, &Pc::default()).unwrap().exe, starter(home));
    }

    /// An install noted by a date gets the first one with a number of ours; one of a later number is not taken back.
    #[test]
    fn an_install_noted_by_its_date_is_earlier_than_any_number() {
        for (noted, tag, gets) in [("v2026.12.25.01", "v3.0.0", true), ("", "v3.0.0", true), ("v3.0.0", "v3.0.0", true), ("v3.0.0", "v3.0.1", true), ("v3.0.1", "v3.0.0", false), ("v3.0.10", "v3.0.9", false)] {
            assert_eq!(no_later_than(noted, tag), gets, "{noted} {tag}");
        }
    }

    /// The process Darner starts ends ten seconds into the game, the game may start itself again, and the same program
    /// compiles pipelines before and behind it: only the game is a session.
    #[test]
    fn the_game_is_the_program_no_helper_started() {
        // Under the name the programs have, and under each they had: a game of an install of then is a game too.
        std::iter::once(STARTER).chain(STARTER_BEFORE).for_each(the_game_under);
        // A program of another name in the same place is not it, nor one of ours by the name alone.
        let (program, helper) = (Path::new(r"C:\n\native\suspect-native.exe"), Path::new(r"C:\n\suspect-native.exe"));
        let has = |id: u32, file: &Path| id == 20 && same_file(file, Path::new(r"C:\n\native\darner.exe"));
        assert_eq!(game_among(&[run("darner.exe", 20, 1)], &has, program, helper, None), Some(20));
        assert_eq!(game_among(&[run("suspect-native.exe", 20, 1)], &has, program, helper, None), None, "it runs from another file");
        assert_eq!(game_among(&[run("other.exe", 20, 1)], &has, program, helper, None), None);
    }

    fn the_game_under(name: &str) {
        let (at, beside) = (PathBuf::from(r"C:\n\native").join(name), PathBuf::from(r"C:\n").join(name));
        let other = PathBuf::from(r"D:\other").join(name);
        let files: &[(u32, &Path)] = &[(10, &beside), (11, &beside), (12, &beside), (20, &at), (21, &at), (22, &at), (30, &other)];
        let has = |id: u32, file: &Path| files.iter().any(|(i, f)| *i == id && same_file(f, file));
        // (What is looked for is always asked by the name of now.)
        let (program, helper) = (Path::new(r"C:\n\native").join(STARTER), Path::new(r"C:\n").join(STARTER));
        let among = |all: &[Running], starter| game_among(all, &has, &program, &helper, starter);
        // Our start (10) with its helper that compiles before play (11 -> 21): no game yet.
        let preparing = [run(name, 10, 1), run(name, 11, 10), run(name, 21, 11), run(name, 30, 1)];
        assert_eq!(among(&preparing, Some(10)), None);
        // The game (20) is our start's own child; the start then ends and the game is still it.
        assert_eq!(among(&[run(name, 10, 1), run(name, 20, 10)], Some(10)), Some(20));
        assert_eq!(among(&[run(name, 20, 10)], None), Some(20));
        // It started itself again (22, child of 20), with the helper waiting behind it (12).
        assert_eq!(among(&[run(name, 12, 10), run(name, 22, 20)], None), Some(22));
        // The game is closed, and the helper compiles the rest with the game's program (12 -> 21): no game.
        assert_eq!(among(&[run(name, 12, 10), run(name, 21, 12)], None), None);
        // Another Darner on this PC is not ours.
        assert_eq!(among(&[run(name, 30, 1)], None), None);
        assert_eq!(among(&[run("explorer.exe", 20, 1)], None), None);
    }

    #[test]
    fn the_engine_of_a_start_is_the_last_one_chosen_while_it_is_there() {
        let info = |installed: bool, verdict: &str| Info { installed, verdict: verdict.into(), ..Info::default() };
        let (yes, no, old) = (info(true, "ok"), info(false, "no_engine"), info(true, "no_mesh_shaders"));
        assert_eq!(pick("", &yes, &yes), CLASSIC, "never chose: the one there was");
        assert_eq!(pick(NATIVE, &yes, &yes), NATIVE);
        assert_eq!(pick(CLASSIC, &yes, &yes), CLASSIC);
        assert_eq!(pick("", &yes, &no), NATIVE, "a new install without Classic");
        assert_eq!(pick(NATIVE, &no, &yes), CLASSIC, "Native was taken away");
        assert_eq!(pick(CLASSIC, &yes, &no), NATIVE);
        assert_eq!(pick("", &old, &yes), CLASSIC, "a card Native does not run");
        assert_eq!(pick("", &no, &no), CLASSIC);
    }

    /// One launcher for every maker's card: which engines a PC is offered (`gpu` "ok") and which one a new install
    /// starts with are the card's own answers. Classic is for NVIDIA's cards alone; Native for any card that does what
    /// it asks. Simulated cards, as a current driver answers Direct3D 12 for them: only an RTX 3070 was at hand.
    #[test]
    fn the_card_says_which_engines_a_pc_is_offered_and_which_one_it_starts_with() {
        use crate::gpu::{verdicts, Card, AMD, INTEL, NVIDIA};
        let card = |vendor, mesh_shaders| Card { vendor, feature_level_12: true, mesh_shaders, sm: 0x68, binding_tier: 3, tiled_tier: 3, enhanced_barriers: Some(true), ..Card::default() };
        let pc = |vendor, mesh_shaders| {
            let card = card(vendor, mesh_shaders);
            // (As `gpu::read` does: Classic is asked about NVIDIA's card alone, Native about the one it would draw with.)
            Pc { features: verdicts((vendor == NVIDIA).then_some(&card), Some(&card), None), ..Pc::default() }
        };
        let s = crate::home::scratch::Scratch::new("native-cards");
        let home = &s.0;
        let look = |chosen: &str, pc: &Pc| {
            let e = engines(home, &Config { engine: chosen.into(), ..Config::default() }, pc);
            (e.active, e.native.gpu == "ok", e.classic.gpu == "ok")
        };
        let (geforce, radeon, arc, too_old) = (pc(NVIDIA, true), pc(AMD, true), pc(INTEL, true), pc(AMD, false));
        // A new install, nothing there yet: what is offered and what is first.
        assert_eq!(look("", &geforce), (CLASSIC, true, true), "both, and the one this edition has always run on it");
        assert_eq!(look("", &radeon), (NATIVE, true, false), "Native alone");
        assert_eq!(look("", &arc), (NATIVE, true, false));
        assert_eq!(look("", &too_old), (CLASSIC, false, false), "neither is offered");
        // Both installed.
        let from = home.root.join("built.exe");
        std::fs::write(&from, b"MZ ours").unwrap();
        install(home, &from, "v1").unwrap();
        let version = home.versions().join("v3.0.0");
        std::fs::create_dir_all(&version).unwrap();
        std::fs::write(version.join(crate::home::ENGINE_EXE), b"x").unwrap();
        assert_eq!((look("", &geforce), look(NATIVE, &geforce), look(CLASSIC, &geforce)), ((CLASSIC, true, true), (NATIVE, true, true), (CLASSIC, true, true)));
        // The card was changed for another maker's, or the folder came from another PC: the choice made on NVIDIA's
        // card does not send this one to an engine it cannot run.
        for other in [&radeon, &arc] {
            assert_eq!((look("", other), look(CLASSIC, other), look(NATIVE, other)), ((NATIVE, true, false), (NATIVE, true, false), (NATIVE, true, false)));
        }
        assert_eq!(look(CLASSIC, &too_old), (CLASSIC, false, false), "nothing runs: the choice stays, and the window says why");
    }

    #[test]
    fn a_start_is_darners_own_command_with_its_folders_apart() {
        let s = crate::home::scratch::Scratch::new("native-plan");
        let home = &s.0;
        let game = home.root.join("game");
        std::fs::create_dir_all(&game).unwrap();
        let mut cfg = Config { game_dir: game.display().to_string(), picture: "series-s".into(), lang: "es".into(), ..Config::default() };
        let pc = Pc::default();
        assert_eq!(plan(home, &cfg, &pc).unwrap_err(), "native:no_engine");
        let from = home.root.join("built.exe");
        std::fs::write(&from, b"not a program").unwrap();
        assert_eq!(install(home, &from, "v1").unwrap_err(), "native:not_a_program");
        std::fs::write(&from, b"MZ program").unwrap();
        let note = install(home, &from, "v3.0.0").unwrap();
        assert_eq!(installed(home), Some(note.clone()));
        assert_eq!(plan(home, &cfg, &pc).unwrap_err(), "native:no_game");
        std::fs::write(game.join(GAME_EXE), b"").unwrap();
        let mut start = plan(home, &cfg, &pc).unwrap();
        assert!(!start.env.contains_key("DARNER_NO_MODS"));
        assert_eq!(start.env["DARNER_MODS_DIR"], home.mods().display().to_string(), "the folder of the Mods page");
        without_mods(&mut start);
        assert_eq!((start.env["DARNER_NO_MODS"].as_str(), start.settings["clean"].as_str()), ("1", "1"), "once without mods, and noted so");
        assert_eq!(start.args, ["run", &game.join(GAME_EXE).display().to_string(), "--console", "series-s"]);
        assert_eq!((start.tag.as_str(), start.exe_sha256.as_str()), ("native-v3.0.0", note.exe_sha256.as_str()));
        assert_eq!(start.env["DARNER_HOME"], home.root.join("native").join("home").display().to_string());
        assert_eq!((start.env["DARNER_UPDATE_CHECK"].as_str(), start.env["DARNER_LANGUAGE"].as_str()), ("0", "es"));
        assert_eq!(start.env["DARNER_PRELOAD_WINDOW"], "0", "the work before the game is shown by this launcher alone");
        assert!(!start.env.contains_key("DARNER_DLSS_PATH"), "no NVIDIA card, none of its files");
        for (choice, want) in [("", None), ("keys", Some(("1", "1"))), ("pad", Some(("0", "0"))), ("other", None)] {
            cfg.native_controls = choice.into();
            let env = plan(home, &cfg, &pc).unwrap().env;
            assert_eq!(env.get("DARNER_MNK").map(String::as_str).zip(env.get("DARNER_NO_PADS").map(String::as_str)), want, "{choice}");
        }
        assert!(start.root.starts_with(&home.root) && !start.root.starts_with(home.versions()), "apart from Classic's versions");
        cfg.picture.clear();
        assert_eq!(plan(home, &cfg, &pc).unwrap().args.len(), 2, "the console of the game's own menu");
        assert!(first_start(home) && !compiling(home));
    }

    #[test]
    fn a_start_is_given_the_files_lent_and_ray_reconstruction_once() {
        use crate::gpu::{Card, NVIDIA};
        let s = crate::home::scratch::Scratch::new("native-lent");
        let home = &s.0;
        let game = home.root.join("game");
        let file = |at: PathBuf| {
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, b"MZ").unwrap();
        };
        file(game.join(GAME_EXE));
        file(home.root.join("built.exe"));
        install(home, &home.root.join("built.exe"), "v3.0.0").unwrap();
        let cfg = Config { game_dir: game.display().to_string(), ..Config::default() };
        let pc = Pc { card: Some(Card { vendor: NVIDIA, arch: Arch::Ampere, ..Card::default() }), ..Pc::default() };
        let given = || plan(home, &cfg, &pc).unwrap().env.get("DARNER_DLSS_PATH").cloned();
        let settings = save_places(home).1.join("settings.ini");
        first_settings(home, &pc);
        assert!(given().is_none() && !settings.exists() && files(home, Arch::Ampere) == Files::default(), "nothing to give");
        // A whole fetch counts by itself; one from before it had Ray Reconstruction is to be asked for again.
        let sdk = darner_home(home).join("nvidia-sdk").join("Streamline").join("bin").join("x64");
        for name in &FETCHED_NVIDIA[..8] {
            file(sdk.join(name));
        }
        assert!(!files(home, Arch::Ampere).dlss);
        file(sdk.join(FETCHED_NVIDIA[8]));
        assert!(files(home, Arch::Ampere).dlss && given().is_none());
        let models = lent(home).join("dlss");
        for name in ["nvngx_dlss.dll", "nvngx_dlssd.dll", "nvngx_dlssnr.dll"] {
            file(models.join(name));
        }
        assert_eq!(given(), Some(models.display().to_string()), "they go before the fetch");
        assert!(files(home, Arch::Ampere).model);
        first_settings(home, &pc);
        assert_eq!(std::fs::read_to_string(&settings).unwrap(), "[picture]\nray_reconstruction = on\n");
        std::fs::write(&settings, "ray_reconstruction = off\n").unwrap();
        first_settings(home, &pc);
        assert_eq!(std::fs::read_to_string(&settings).unwrap(), "ray_reconstruction = off\n", "the player's own stays");
    }

    #[test]
    fn classics_saved_games_are_copied_once_and_never_over_natives() {
        let s = crate::home::scratch::Scratch::new("native-saves");
        let home = &s.0;
        let (from, to) = save_places(home);
        assert!(!saves_to_bring(home));
        assert_eq!(bring_saves(home).unwrap_err(), "native:no_saves_to_bring");
        std::fs::create_dir_all(from.join("saves").join("0009000000000001")).unwrap();
        std::fs::create_dir_all(from.join("storage")).unwrap();
        std::fs::write(from.join("saves").join("0009000000000001").join("manifest"), b"classic").unwrap();
        std::fs::write(from.join("storage").join("profile"), b"p").unwrap();
        std::fs::write(from.join("settings.ini"), b"classic's own").unwrap();
        // (An empty folder of Native's own is no saved game.)
        std::fs::create_dir_all(to.join("saves")).unwrap();
        assert!(saves_to_bring(home));
        bring_saves(home).unwrap();
        assert_eq!(std::fs::read(to.join("saves").join("0009000000000001").join("manifest")).unwrap(), b"classic");
        assert_eq!(std::fs::read(to.join("storage").join("profile")).unwrap(), b"p");
        assert!(!to.join("settings.ini").exists(), "the settings are each engine's own");
        assert_eq!(std::fs::read(from.join("saves").join("0009000000000001").join("manifest")).unwrap(), b"classic", "Classic's stay");
        // Native has its own now: nothing is brought a second time.
        std::fs::write(to.join("saves").join("0009000000000001").join("manifest"), b"native").unwrap();
        assert!(!saves_to_bring(home));
        assert_eq!(bring_saves(home).unwrap_err(), "native:no_saves_to_bring");
        assert_eq!(std::fs::read(to.join("saves").join("0009000000000001").join("manifest")).unwrap(), b"native");
    }
}
