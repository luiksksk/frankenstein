//! A newer version of this program, from the releases of its own page on GitHub.
//!
//! The page is built in (`SUSPECT_NATIVE_UPDATES=<owner>/<repository>`); a build without it never looks. A start of the game from a console (a double
//! click has one) reads `update.txt` of the latest release, and where that names a newer version the player is asked. On a "yes" the program is
//! fetched beside this one, its length and SHA-256 are compared with what `update.txt` says, and it takes this one's place and name. The old one stays
//! as `<name>.old`, to go back to. Saves, settings and what was compiled lie in other places and are not touched.
//!
//! Nothing about the player or the PC is sent: these are two plain downloads. Without the internet, or an answer in a minute, the game just starts. A launcher that
//! reads our output is only told in one line; it may have its own way (`SUSPECT_NATIVE_NO_UPDATE=1`: not even that).

use std::ffi::c_void;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use windows_sys::Win32::Networking::WinHttp::*;

/// Whose releases: `<owner>/<repository>`.
const PAGE: Option<&str> = option_env!("SUSPECT_NATIVE_UPDATES");
/// The version this is, as the build was told it (`v0.1.0`).
const THIS: Option<&str> = option_env!("SUSPECT_NATIVE_BUILD");
/// `1`: never looks.
const OFF: &str = "SUSPECT_NATIVE_NO_UPDATE";
/// For tests: another place to look, on this PC only (`http://127.0.0.1:<port>/`).
const TEST: &str = "SUSPECT_NATIVE_UPDATE_TEST";
const SHEET: &str = "update.txt";
const LARGEST: u64 = 200 << 20;
/// So long the question waits: nobody may see it (a launcher with a console it hides).
const ANSWER: Duration = Duration::from_secs(60);

type Version = [u32; 3];

/// What `update.txt` says: a word and its value on each line.
#[derive(Debug, PartialEq)]
struct Sheet {
    version: Version,
    file: String,
    bytes: u64,
    sha256: [u8; 32],
    news: String,
}

fn version(text: &str) -> Option<Version> {
    let mut parts = text.trim().trim_start_matches('v').split('.').map(|n| n.parse().ok());
    let all = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(all)
}

fn said([a, b, c]: Version) -> String {
    format!("{a}.{b}.{c}")
}

/// A plain name of a program: no folders, nothing that means something in an address.
fn is_plain(name: &str) -> bool {
    name.ends_with(".exe") && name.len() < 64 && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.')) && !name.starts_with('.')
}

fn sheet(text: &str) -> Result<Sheet> {
    let value = |word: &str| text.lines().find_map(|l| l.trim().strip_prefix(word)?.strip_prefix(' ').map(str::trim)).with_context(|| format!("no \"{word}\""));
    let (hex, mut sha256) = (value("sha256")?, [0; 32]);
    ensure!(hex.len() == 64 && hex.is_ascii(), "no SHA-256");
    for (to, at) in sha256.iter_mut().zip((0..64).step_by(2)) {
        *to = u8::from_str_radix(&hex[at..at + 2], 16)?;
    }
    let sheet = Sheet {
        version: version(value("version")?).context("no version")?,
        file: value("file")?.to_owned(),
        bytes: value("bytes")?.parse()?,
        sha256,
        news: value("news").unwrap_or_default().chars().filter(|c| !c.is_control()).take(300).collect(),
    };
    ensure!(is_plain(&sheet.file), "not a program's name");
    ensure!((1..=LARGEST).contains(&sheet.bytes), "not a program's length");
    Ok(sheet)
}

/// The addresses of the sheet and, for a sheet, of the program.
struct Place(String);

impl Place {
    fn now() -> Option<Place> {
        if let Some(test) = std::env::var(TEST).ok().filter(|t| t.starts_with("http://127.0.0.1:")) {
            return Some(Place(test));
        }
        let page = PAGE?.trim();
        (page.split('/').count() == 2 && !page.starts_with('/') && !page.ends_with('/')).then(|| Place(page.to_owned()))
    }

    fn is_test(&self) -> bool {
        self.0.starts_with("http://")
    }

    fn sheet(&self) -> String {
        if self.is_test() { format!("{}{SHEET}", self.0) } else { format!("https://github.com/{}/releases/latest/download/{SHEET}", self.0) }
    }

    fn program(&self, sheet: &Sheet) -> String {
        if self.is_test() { format!("{}{}", self.0, sheet.file) } else { format!("https://github.com/{}/releases/download/v{}/{}", self.0, said(sheet.version), sheet.file) }
    }
}

struct Net(*mut c_void);

impl Net {
    fn of(handle: *mut c_void) -> Result<Net> {
        if handle.is_null() { Err(std::io::Error::last_os_error().into()) } else { Ok(Net(handle)) }
    }
}

impl Drop for Net {
    fn drop(&mut self) {
        // SAFETY: ours, once.
        unsafe { WinHttpCloseHandle(self.0) };
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn fine(done: i32) -> Result<()> {
    if done == 0 { Err(std::io::Error::last_os_error().into()) } else { Ok(()) }
}

/// Hands what lies at `address` to `take`, piece by piece. (Windows follows GitHub's way to its files, and never from https to http.)
fn fetch(address: &str, patience: i32, take: &mut dyn FnMut(&[u8]) -> Result<()>) -> Result<()> {
    let (secure, rest) = match address.split_once("://") {
        Some(("https", rest)) => (true, rest),
        Some(("http", rest)) if rest.starts_with("127.0.0.1:") => (false, rest),
        _ => bail!("not an address to fetch from"),
    };
    let (host, path) = rest.split_once('/').context("an address without a file")?;
    let (host, port) = host.split_once(':').map_or(Ok((host, if secure { 443 } else { 80 })), |(host, port)| port.parse().map(|port| (host, port)))?;
    let (agent, host, path) = (wide("FRANKENSTEIN"), wide(host), wide(&format!("/{path}")));
    // SAFETY: strings that end with a nought and live through the calls, handles that are closed in the reverse order, and buffers of the lengths said.
    unsafe {
        let session = Net::of(WinHttpOpen(agent.as_ptr(), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, null(), null(), 0))?;
        fine(WinHttpSetTimeouts(session.0, patience, patience, patience, patience))?;
        let server = Net::of(WinHttpConnect(session.0, host.as_ptr(), port, 0))?;
        let flags = if secure { WINHTTP_FLAG_SECURE } else { 0 };
        let asked = Net::of(WinHttpOpenRequest(server.0, wide("GET").as_ptr(), path.as_ptr(), null(), null(), null(), flags))?;
        fine(WinHttpSendRequest(asked.0, null(), 0, null(), 0, 0, 0))?;
        fine(WinHttpReceiveResponse(asked.0, null_mut()))?;
        let (mut status, mut len) = (0u32, 4u32);
        fine(WinHttpQueryHeaders(asked.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, null(), (&raw mut status).cast(), &mut len, null_mut()))?;
        ensure!(status == 200, "the answer is {status}");
        let mut piece = vec![0u8; 256 << 10];
        loop {
            let mut read = 0;
            fine(WinHttpReadData(asked.0, piece.as_mut_ptr().cast(), piece.len() as u32, &mut read))?;
            if read == 0 {
                return Ok(());
            }
            take(&piece[..read as usize])?;
        }
    }
}

fn sha256(bytes: &[u8]) -> Result<[u8; 32]> {
    use windows_sys::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};
    let mut sum = [0; 32];
    // SAFETY: buffers of the lengths said; the handle is Windows' own for this kind.
    let status = unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, null(), 0, bytes.as_ptr(), u32::try_from(bytes.len())?, sum.as_mut_ptr(), 32) };
    ensure!(status == 0, "Windows made no SHA-256 ({status:#x})");
    Ok(sum)
}

fn is_whole(program: &[u8], sheet: &Sheet) -> Result<()> {
    ensure!(program.len() as u64 == sheet.bytes, "{} bytes came instead of {}", program.len(), sheet.bytes);
    ensure!(sha256(program)? == sheet.sha256, "its SHA-256 is not the one of the release");
    ensure!(program.starts_with(b"MZ"), "it is no program");
    Ok(())
}

fn beside(program: &Path, end: &str) -> PathBuf {
    let mut name = program.file_name().unwrap_or_default().to_owned();
    name.push(end);
    program.with_file_name(name)
}

/// Puts `new` in the place of `program`, which may run: Windows lets it be renamed. If it cannot be done, everything is as it was.
fn put(program: &Path, new: &[u8]) -> Result<()> {
    let (fresh, old) = (beside(program, ".new"), beside(program, ".old"));
    let written = std::fs::File::create(&fresh).and_then(|mut file| file.write_all(new).and_then(|()| file.sync_all()));
    if let Err(why) = written {
        let _ = std::fs::remove_file(&fresh);
        return Err(why).with_context(|| format!("writing {}", fresh.display()));
    }
    // (Of an earlier update.)
    let _ = std::fs::remove_file(&old);
    if let Err(why) = std::fs::rename(program, &old) {
        let _ = std::fs::remove_file(&fresh);
        return Err(why).with_context(|| format!("renaming {}", program.display()));
    }
    if let Err(why) = std::fs::rename(&fresh, program) {
        std::fs::rename(&old, program).with_context(|| format!("{why}; and the old one is now {}", old.display()))?;
        let _ = std::fs::remove_file(&fresh);
        return Err(why).context("renaming the new one");
    }
    Ok(())
}

/// The few words of this, in Portuguese or else in English.
fn words<'a>(portuguese: &'a str, english: &'a str) -> &'a str {
    if suspect_core::i18n::language().starts_with("pt") { portuguese } else { english }
}

/// Whether a key was pressed in the console within `patience`; what was typed is still there to be read.
fn typed(patience: Duration) -> bool {
    use windows_sys::Win32::System::Console::{GetStdHandle, INPUT_RECORD, KEY_EVENT, PeekConsoleInputW, STD_INPUT_HANDLE};
    let until = Instant::now() + patience;
    loop {
        let (mut events, mut count) = ([INPUT_RECORD::default(); 128], 0);
        // SAFETY: the buffer has the length said; of an event only what its kind says is read.
        let key = unsafe {
            if PeekConsoleInputW(GetStdHandle(STD_INPUT_HANDLE), events.as_mut_ptr(), events.len() as u32, &mut count) == 0 {
                return false;
            }
            events[..count as usize].iter().any(|e| u32::from(e.EventType) == KEY_EVENT && e.Event.KeyEvent.bKeyDown != 0)
        };
        if key || Instant::now() >= until {
            return key;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Only Enter alone or a word for yes is one. An input that ended is none.
fn says_yes(read: usize, answer: &str) -> bool {
    let answer = answer.trim().to_lowercase();
    read > 0 && matches!(&*answer, "" | "s" | "sim" | "y" | "yes")
}

/// Looks for a newer version. `Some`: it was put in this one's place, was started and ended with this code, with which this one has to end too.
pub(crate) fn at_start() -> Option<i32> {
    if std::env::var(OFF).is_ok_and(|v| v.trim() == "1") {
        return None;
    }
    let (Some(place), Some(this)) = (Place::now(), THIS.and_then(version)) else { return None };
    let mut text = Vec::new();
    let mut take = |piece: &[u8]| {
        ensure!(text.len() + piece.len() <= 4096, "too long");
        text.extend_from_slice(piece);
        Ok(())
    };
    let new = match fetch(&place.sheet(), 4_000, &mut take).and_then(|()| sheet(&String::from_utf8_lossy(&text))) {
        Ok(new) => new,
        Err(why) => {
            println!("update         not known whether there is a newer version: {why:#}");
            return None;
        }
    };
    if new.version <= this {
        println!("update         {} is the latest version", said(this));
        return None;
    }
    println!("update         version {} is there (this is {}): {}", said(new.version), said(this), place.program(&new));
    if !suspect_core::console::can_ask() {
        return None;
    }
    if !new.news.is_empty() {
        println!("               {}", new.news);
    }
    print!("{} ", words("Atualizar agora? Saves, configurações e shaders ficam. [S/n]", "Update now? Saves, settings and shaders stay. [Y/n]"));
    let _ = std::io::stdout().flush();
    let mut answer = String::new();
    if !typed(ANSWER) {
        println!();
        return None;
    }
    if !std::io::stdin().read_line(&mut answer).is_ok_and(|read| says_yes(read, &answer)) {
        return None;
    }
    match update(&place, &new) {
        Ok(code) => Some(code),
        Err(why) => {
            println!("update         {}: {why:#}", words("não deu para atualizar; o jogo abre nesta versão", "it could not be updated; the game starts in this version"));
            None
        }
    }
}

fn update(place: &Place, new: &Sheet) -> Result<i32> {
    let program = std::env::current_exe().context("this program's own path")?;
    // (A folder nothing can be written to is told before the download.)
    let fresh = beside(&program, ".new");
    std::fs::File::create(&fresh).with_context(|| format!("writing {}", fresh.display()))?;
    let _ = std::fs::remove_file(&fresh);
    let (mut bytes, mut shown) = (Vec::with_capacity(new.bytes as usize), 0);
    fetch(&place.program(new), 30_000, &mut |piece| {
        ensure!((bytes.len() + piece.len()) as u64 <= new.bytes, "more came than the release has");
        bytes.extend_from_slice(piece);
        let part = bytes.len() as u64 * 100 / new.bytes;
        if part >= shown + 5 || part == 100 && shown < 100 {
            shown = part;
            print!("\r{} {part} %   ", words("baixando", "downloading"));
            let _ = std::io::stdout().flush();
        }
        Ok(())
    })?;
    println!();
    is_whole(&bytes, new)?;
    put(&program, &bytes)?;
    println!("update         {}", said(new.version));
    let mut command = std::process::Command::new(&program);
    command.args(std::env::args_os().skip(1)).env(OFF, "1");
    // (What we print goes through the play log's pipe, which ends with us: the new one gets the console itself, and makes a log of its own.)
    if let Ok(console) = std::fs::File::options().read(true).write(true).open("CONOUT$")
        && let Ok(too) = console.try_clone()
    {
        command.stdout(console).stderr(too);
    }
    match command.spawn() {
        // (Who waits for us waits for the game's start, and reads how it went.)
        Ok(mut started) => Ok(started.wait().ok().and_then(|how| how.code()).unwrap_or(1)),
        Err(why) => {
            // (A virus scanner may hold it, for one: back to what is known to run.)
            let _ = std::fs::remove_file(&program);
            std::fs::rename(beside(&program, ".old"), &program).context("going back to the old version")?;
            Err(why).context("starting the new version")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    const SUM: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    fn text(version: &str, file: &str, bytes: usize, sum: &str) -> String {
        format!("version {version}\nfile {file}\nbytes {bytes}\nsha256 {sum}\nnews menos travadas\n")
    }

    #[test]
    fn a_sheet_is_read_and_a_bad_one_refused() {
        let good = sheet(&text("0.1.1", "frankenstein.exe", 3, SUM)).unwrap();
        assert_eq!((good.version, &*good.file, good.bytes, &*good.news), ([0, 1, 1], "frankenstein.exe", 3, "menos travadas"));
        assert_eq!(good.sha256, sha256(b"abc").unwrap());
        for (version, file, bytes, sum) in [
            ("0.1", "a.exe", 3, SUM),
            ("0.1.1.2", "a.exe", 3, SUM),
            ("0.1.1", "../a.exe", 3, SUM),
            ("0.1.1", r"b\a.exe", 3, SUM),
            ("0.1.1", "a.dll", 3, SUM),
            ("0.1.1", "a.exe", 0, SUM),
            ("0.1.1", "a.exe", 1 << 30, SUM),
            ("0.1.1", "a.exe", 3, "abcd"),
        ] {
            assert!(sheet(&text(version, file, bytes, sum)).is_err(), "{version} {file} {bytes} {sum}");
        }
        assert!(sheet("<html>").is_err());
    }

    #[test]
    fn versions_are_compared_by_their_numbers() {
        assert!(version("0.1.10") > version("v0.1.9"));
        assert!(version("1.0.0") > version("0.9.9"));
        assert_eq!(version("dev"), None);
    }

    #[test]
    fn only_a_yes_is_one() {
        assert!(says_yes(2, "\r\n") && says_yes(3, "S\r\n") && says_yes(5, "yes\r\n"));
        assert!(!says_yes(0, "") && !says_yes(3, "n\r\n") && !says_yes(10, "cancelar\r\n") && !says_yes(5, "não\r\n"));
    }

    #[test]
    fn only_whole_programs_are_taken() {
        let program = b"MZ and more".to_vec();
        let of = |bytes: &[u8]| Sheet { version: [1, 0, 0], file: "a.exe".into(), bytes: bytes.len() as u64, sha256: sha256(bytes).unwrap(), news: String::new() };
        assert!(is_whole(&program, &of(&program)).is_ok());
        assert!(is_whole(b"MZ and mor3", &of(&program)).is_err());
        assert!(is_whole(b"MZ", &of(&program)).is_err());
        assert!(is_whole(b"abc", &of(b"abc")).is_err());
    }

    #[test]
    fn the_new_one_takes_the_name_and_the_old_one_stays() {
        let at = std::env::temp_dir().join(format!("suspect-update-{}", std::process::id()));
        std::fs::create_dir_all(&at).unwrap();
        let program = at.join("game.exe");
        std::fs::write(&program, b"one").unwrap();
        for (new, old) in [(&b"two"[..], &b"one"[..]), (b"three", b"two")] {
            put(&program, new).unwrap();
            assert_eq!(std::fs::read(&program).unwrap(), new);
            assert_eq!(std::fs::read(at.join("game.exe.old")).unwrap(), old);
            assert!(!at.join("game.exe.new").exists());
        }
        std::fs::remove_dir_all(&at).unwrap();
    }

    #[test]
    fn it_is_fetched_from_this_pc_and_from_nowhere_else_without_https() {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = server.local_addr().unwrap().port();
        let answers = std::thread::spawn(move || {
            for answer in ["HTTP/1.1 200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\nabc", "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"] {
                let (mut to, _) = server.accept().unwrap();
                let _ = to.read(&mut [0; 2048]);
                to.write_all(answer.as_bytes()).unwrap();
            }
        });
        let get = |address: &str| {
            let mut all = Vec::new();
            fetch(address, 3_000, &mut |piece| {
                all.extend_from_slice(piece);
                Ok(())
            })
            .map(|()| all)
        };
        assert_eq!(get(&format!("http://127.0.0.1:{port}/a")).unwrap(), b"abc");
        assert!(get(&format!("http://127.0.0.1:{port}/b")).is_err());
        answers.join().unwrap();
        assert!(get("http://example.com/a").is_err());
        assert!(get("ftp://127.0.0.1:1/a").is_err());
    }
}
