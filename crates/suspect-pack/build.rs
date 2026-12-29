//! Compiles our own HLSL (`shaders/replace` of Darner) for the programs we wrote ourselves, so that a player's PC needs no compiler.
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

#[path = "../../apps/suspect/build_support/dxc_path.rs"]
#[allow(dead_code, reason = "Suspect Native's own build uses all of it")]
mod dxc_path;

fn dxc() -> PathBuf {
    let named = std::env::var_os("DXC").filter(|d| !d.is_empty());
    if let Some(named) = named.as_ref().filter(|n| !dxc_path::is_bare(n)) {
        return named.into();
    }
    let kits = Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
    let newest = std::fs::read_dir(kits).into_iter().flatten().flatten().map(|v| v.path().join(r"x64\dxc.exe")).filter(|p| p.is_file()).max();
    if let (None, Some(kit)) = (&named, newest) {
        return kit;
    }
    let name = named.unwrap_or_else(|| "dxc".into());
    let (path, ext) = (std::env::var_os("PATH").unwrap_or_default(), std::env::var("PATHEXT").unwrap_or_default());
    dxc_path::on_path(&name, &path, Some(ext.as_str()), Path::is_file).unwrap_or_else(|| name.into())
}

/// Of the program that says which pixels get a ray of the reflections, for its raw form (from VODKA, whose raw reflections are by Beer; GPL-3.0-or-later):
/// how likely one is stands against a pattern that moves with the frames, and in the raw form only what is certain gets one.
const RAW: (&str, &str, &str) = ("f0c91b4d2578f5bf.compute", "return max(t2, t1) > ign;", "return max(t2, t1) >= 1.0f;");

/// The forms a source of ours is compiled in.
struct Job<'a> {
    name: String,
    from: &'a Path,
    /// Its views at registers.
    tabled: bool,
    raw: bool,
    /// Its rays all miss (`no_rays.hlsli`), for a card that refuses a program that traces.
    no_rays: bool,
    /// Without the `fast` flag on any operation (`-Gis`), for AMD's cards: their compiler takes the guards against numbers without end out otherwise.
    exact: bool,
    /// For cards whose waves have 64 lanes and no fewer (`waves_of_64.hlsli`).
    wide: bool,
}

/// Whether a source requires waves of 32 lanes, which such a card refuses.
fn narrow(text: &str) -> bool {
    text.lines().any(|l| l.split("//").next().unwrap_or_default().contains("[WaveSize("))
}

/// The threads of a group, where the source says them in numbers.
fn threads(text: &str) -> Option<u32> {
    let said = text.lines().filter_map(|l| l.split("//").next()?.split_once("[numthreads(")?.1.split_once(')')).map(|(n, _)| n).last()?;
    said.split(',').map(|n| n.trim().trim_end_matches('u').parse::<u32>().ok()).product()
}

fn main() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders/replace");
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR"));
    let dxc = dxc();
    println!("cargo:rerun-if-changed={}", root.display());
    println!("cargo:rerun-if-env-changed=DXC");
    // (`<hash>.<stage>.hlsl` alone: `.rooted.hlsl` is for lists behind root views, which this port has not.)
    let mut sources: Vec<(String, PathBuf)> = std::fs::read_dir(&root)
        .expect("shaders/replace")
        .flatten()
        .filter_map(|e| Some((e.file_name().to_str()?.strip_suffix(".hlsl")?.to_owned(), e.path())))
        .filter(|(name, _)| name.split('.').count() == 2)
        .collect();
    sources.sort();
    // Each as it is, and those with a `.tabled` file with their views at registers too.
    let mut jobs: Vec<Job> = sources.iter().map(|(name, from)| Job { name: name.clone(), from, tabled: false, raw: false, no_rays: false, exact: false, wide: false }).collect();
    jobs.extend(sources.iter().filter(|(name, _)| root.join(format!("{name}.tabled")).is_file()).map(|(name, from)| Job { name: format!("{name}.tabled"), from, tabled: true, raw: false, no_rays: false, exact: false, wide: false }));
    // And those that trace once more without.
    let traces = |name: &str| root.join(format!("{name}.views")).is_file();
    jobs.extend(sources.iter().filter(|(name, _)| traces(name)).map(|(name, from)| Job { name: format!("{name}.no-rays"), from, tabled: false, raw: false, no_rays: true, exact: false, wide: false }));
    // And both once more for AMD's cards. (Views at registers and the raw forms are for NVIDIA's alone.)
    let exact: Vec<Job> = jobs.iter().filter(|j| !j.tabled).map(|j| Job { name: format!("{}.exact", j.name), exact: true, ..*j }).collect();
    // And for the older of those, which trace no rays, with other waves.
    let said = |from: &Path| std::fs::read_to_string(from).expect("a source");
    let wide = sources.iter().filter(|(_, from)| narrow(&said(from)));
    let wide: Vec<Job> = wide.map(|(name, from)| Job { name: format!("{name}.wide"), from, tabled: false, raw: false, no_rays: traces(name), exact: true, wide: true }).collect();
    assert!(!wide.is_empty(), "none of ours requires a size of its waves");
    let raw: Vec<Job> = jobs.iter().filter(|j| j.name.starts_with(RAW.0)).map(|j| Job { name: format!("{}.raw", j.name), raw: true, ..*j }).collect();
    assert!(!raw.is_empty(), "{} is not there for its raw form", RAW.0);
    jobs.extend(raw);
    jobs.extend(exact);
    jobs.extend(wide);
    let (next, failed) = (AtomicUsize::new(0), Mutex::new(Vec::new()));
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| {
                while let Some(Job { name, from, tabled, raw, no_rays, exact, wide }) = jobs.get(next.fetch_add(1, Relaxed)) {
                    let profile = match name.split('.').nth(1).expect("two parts") {
                        "compute" => "cs_6_6",
                        "pixel" => "ps_6_6",
                        "vertex" => "vs_6_6",
                        "mesh" => "ms_6_6",
                        other => panic!("{name}: stage {other}"),
                    };
                    let to = out.join(format!("{name}.dxil"));
                    // (What Darner's ray programs count for its log: nobody binds a place for that here.)
                    let text = std::fs::read_to_string(from).expect("a source");
                    let kept: String = text.lines().filter(|l| !l.trim_start().starts_with("rt_counts.") && !l.contains("rt_counts : register(u252")).map(|l| l.to_owned() + "\n").collect();
                    let kept = if *raw {
                        assert_eq!(kept.matches(RAW.1).count(), 1, "{name}: the place of its raw form");
                        kept.replace(RAW.1, RAW.2)
                    } else {
                        kept
                    };
                    let kept = if *no_rays { "#include \"no_rays.hlsli\"\n".to_owned() + &kept } else { kept };
                    // (A Radeon is given no ray that comes from infinity or goes nowhere: `sound_rays.hlsli`.)
                    let traced = *exact && !*no_rays && from.with_extension("views").is_file();
                    let kept = if traced { "#include \"sound_rays.hlsli\"\n".to_owned() + &kept } else { kept };
                    let kept = match wide {
                        true => format!("{}#include \"waves_of_64.hlsli\"\n{kept}", if threads(&text).is_some_and(|n| n <= 32) { "#define SUSPECT_NATIVE_ONE_WAVE\n" } else { "" }),
                        false => kept,
                    };
                    let source = out.join(format!("{name}.hlsl"));
                    std::fs::write(&source, kept).expect("a source without its counts");
                    let run = Command::new(&dxc)
                        .args(["-nologo", "-T", profile, "-E", "main", "-HV", "2021", "-O3", "-Qstrip_reflect", "-Qstrip_debug", "-DSUSPECT_NATIVE_VIEW_HEAP_SIZE=1000000u"])
                        .args(tabled.then_some("-DSUSPECT_NATIVE_PACK_TABLES"))
                        .args(exact.then_some("-Gis"))
                        .arg("-I")
                        .arg(&root)
                        .arg(&source)
                        .arg("-Fo")
                        .arg(&to)
                        .output();
                    match run {
                        Ok(run) if run.status.success() => {}
                        Ok(run) => failed.lock().unwrap().push(format!("{name}: {}", String::from_utf8_lossy(&run.stderr))),
                        Err(e) => failed.lock().unwrap().push(format!("{}: {e}; name the compiler in DXC", dxc.display())),
                    }
                }
            });
        }
    });
    let failed = failed.into_inner().unwrap();
    assert!(failed.is_empty(), "our programs:\n{}", failed.join("\n"));
    // All their code as one deflated file, and where each has its own in it. Forms of one program lie side by side.
    let mut all: Vec<u8> = Vec::new();
    let mut put = |name: String| {
        let code = std::fs::read(out.join(format!("{name}.dxil"))).expect("a compiled program");
        all.extend(&code);
        format!("&all[{}..{}]", all.len() - code.len(), all.len())
    };
    let mut list = String::from("fn ours(all: &'static [u8]) -> Vec<Ours> {\n    vec![\n");
    for (name, _) in &sources {
        let (hash, stage) = name.split_once('.').expect("two parts");
        // (The form with its views at registers, where the program has one.)
        let tabled = match root.join(format!("{name}.tabled")).is_file() {
            true => format!("Some({})", put(format!("{name}.tabled"))),
            false => "None".to_owned(),
        };
        let text = |kind: &str| {
            let at = root.join(format!("{name}.{kind}"));
            if at.is_file() { format!("Some(include_str!({at:?}))") } else { "None".to_owned() }
        };
        let mut raw = |form: &str| match name == RAW.0 && jobs.iter().any(|j| j.name == format!("{name}{form}")) {
            true => format!("Some({})", put(format!("{name}{form}"))),
            false => "None".to_owned(),
        };
        let raw = format!("[{}, {}]", raw(".raw"), raw(".tabled.raw"));
        let no_rays = match traces(name) {
            true => format!("Some({})", put(format!("{name}.no-rays"))),
            false => "None".to_owned(),
        };
        let code = put(name.clone());
        let exact = put(format!("{name}.exact"));
        let exact_no_rays = match traces(name) {
            true => format!("Some({})", put(format!("{name}.no-rays.exact"))),
            false => "None".to_owned(),
        };
        let wide = match narrow(&said(&root.join(format!("{name}.hlsl")))) {
            true => format!("Some({})", put(format!("{name}.wide"))),
            false => "None".to_owned(),
        };
        list += &format!("        Ours {{ hash: 0x{hash}, stage: {stage:?}, code: {code}, views: {}, interface: {}, tabled: {tabled}, raw: {raw}, no_rays: {no_rays}, wide: {wide}, exact: {exact}, exact_no_rays: {exact_no_rays}, registers: {} }},\n", text("views"), text("interface"), text("tabled"));
    }
    list += "    ]\n}\n";
    std::fs::write(out.join("ours.bin"), &all).expect("our programs");
    std::fs::write(out.join("ours.rs"), list).expect("the list of our programs");
}
