//! The story of one pixel: which draws and dispatches changed the middle of the picture, with what programs and textures, and from what value to
//! what (`docs/PC_RENDER.md`, "Looking at it").
//!
//! [`super::sheet`] answers which pass is the first that is wrong. This answers which call it was, and, over [`KEPT`] frames in a row, what is
//! different in the frames where the place flickers. While it runs, the texel under the cross hair is copied in front of each call and behind it, out of
//! every texture as wide for its height as the picture. That costs a frame many barriers: only when asked for, and nothing but a look at one
//! flag otherwise ([`on`]).
//!
//! What it does not see: depth and textures of several samples (a part of those cannot be copied), volumes, and what copies and clears change.
//! The last shows as a value in front of a call that is not the one behind the call before it.
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use windows::Win32::Graphics::Direct3D12::*;
use windows::core::Interface;

use super::decode::texel_bytes;
use super::files::FileTexture;
use super::layouts::Range;
use super::sheet;
use super::textures::Tex;
use crate::d3d::err;

/// Frames in a row that are looked at.
const KEPT: usize = 30;
/// Frames until the card is through with one for certain.
const WAITS: u32 = 8;
/// Bytes of a texel's place, of a row of places, and rows of one piece of a buffer.
const PLACE: u32 = 16;
const ROW: u32 = D3D12_TEXTURE_DATA_PITCH_ALIGNMENT;
const ROWS: u32 = 4096;
const PIECES: u32 = 4;
const IN_ROW: u32 = ROW / PLACE;
const IN_PIECE: u32 = IN_ROW * ROWS;
/// Places of one frame.
const MOST: u32 = IN_PIECE * PIECES;

static ASKED: Mutex<Option<PathBuf>> = Mutex::new(None);
static ANY: AtomicBool = AtomicBool::new(false);
static ON: AtomicBool = AtomicBool::new(false);
/// Lists that went to the card's queues are noted.
static FOLLOWS: AtomicBool = AtomicBool::new(false);
static NOW: Mutex<Option<Story>> = Mutex::new(None);
static NEXT: AtomicU64 = AtomicU64::new(0);

fn now() -> MutexGuard<'static, Option<Story>> {
    NOW.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Wants the story of the middle of the picture, in `<path>-pixel.txt`. `false`: there is one under way.
pub(super) fn ask(path: &Path) -> bool {
    if now().is_some() || ANY.load(Relaxed) {
        return false;
    }
    *ASKED.lock().unwrap_or_else(PoisonError::into_inner) = Some(path.to_owned());
    ANY.store(true, Relaxed);
    true
}

/// Whether calls that are recorded now are looked at.
#[inline]
pub(super) fn on() -> bool {
    ON.load(Relaxed)
}

/// List `number` goes to a queue of the card.
#[inline]
pub(super) fn ran(number: u64) {
    if FOLLOWS.load(Relaxed)
        && let Some(story) = now().as_mut()
    {
        story.ran.push(number);
    }
}

/// A part of a texture a call may change, and where in it the place is.
pub(super) struct Part {
    pub(super) tex: Arc<Tex>,
    pub(super) range: Range,
    size: [u32; 2],
    at: [u32; 2],
}

/// What a call found in front of it: the parts, each with its texel's place.
pub(super) struct Before {
    pub(super) parts: Vec<Part>,
    places: Vec<Option<u32>>,
}

/// A texel in front of a call and behind it.
struct Seen {
    tex: u32,
    format: u32,
    size: [u32; 2],
    places: [u32; 2],
}

struct Line {
    frame: usize,
    list: u64,
    number: u64,
    programs: String,
    call: String,
    reads: String,
    seen: Vec<Seen>,
}

/// What is looked at, and what was found.
struct Story {
    path: PathBuf,
    /// Where in the picture, from 0 to 1.
    aim: [f32; 2],
    /// The picture's size. Without one every texture counts.
    picture: Option<[u64; 2]>,
    frames: Vec<ID3D12Resource>,
    used: u32,
    /// Texels there was no room for.
    missed: u64,
    lines: Vec<Line>,
    ran: Vec<u64>,
    files: Vec<(usize, String)>,
    /// Frames since the last that was looked at.
    over: u32,
}

// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Story {}

fn memory(device: &ID3D12Device) -> Result<ID3D12Resource, String> {
    sheet::buffer(device, u64::from(ROW * ROWS * PIECES), D3D12_HEAP_TYPE_READBACK)
}

fn begin(device: &ID3D12Device, path: PathBuf, aim: [f32; 2], picture: Option<[u64; 2]>) -> Result<(), String> {
    let frames = vec![memory(device)?];
    let story = Story { path, aim, picture, frames, used: 0, missed: 0, lines: Vec::new(), ran: Vec::new(), files: Vec::new(), over: 0 };
    *now() = Some(story);
    FOLLOWS.store(true, Relaxed);
    ON.store(true, Relaxed);
    Ok(())
}

/// A frame ended.
pub(super) fn frame(device: &ID3D12Device) {
    if !ANY.load(Relaxed) {
        return;
    }
    let asked = ASKED.lock().unwrap_or_else(PoisonError::into_inner).take();
    if let Some(path) = asked {
        if let Err(why) = begin(device, path, [0.5; 2], Some(super::targets::picture())) {
            ANY.store(false, Relaxed);
            tell(&format!("nao deu certo: {why}"));
        }
        return;
    }
    let done = {
        let mut now = now();
        let Some(story) = now.as_mut() else { return };
        if on() {
            let next = if story.frames.len() < KEPT { memory(device).ok() } else { None };
            match next {
                Some(next) => {
                    story.frames.push(next);
                    story.used = 0;
                }
                None => ON.store(false, Relaxed),
            }
            return;
        }
        story.over += 1;
        if story.over < WAITS {
            return;
        }
        FOLLOWS.store(false, Relaxed);
        now.take()
    };
    ANY.store(false, Relaxed);
    let Some(story) = done else { return };
    let write = move || {
        let mut file = story.path.clone().into_os_string();
        file.push("-pixel.txt");
        match story.text().and_then(|text| std::fs::write(&file, text).map_err(|e| e.to_string())) {
            Ok(()) => tell("Pronto: o arquivo -pixel.txt foi gravado"),
            Err(why) => tell(&format!("nao deu certo: {why}")),
        }
    };
    if let Err(why) = std::thread::Builder::new().name("pc-pixel".into()).spawn(write) {
        tracing::warn!("PC renderer: the story of a pixel: {why}");
    }
}

fn tell(what: &str) {
    crate::panels::notice("Inspetor de pixel", what);
}

/// The place in a part of a texture, if it is one that is looked at.
pub(super) fn part(tex: &Arc<Tex>, range: Range) -> Option<Part> {
    let now = now();
    let story = now.as_ref()?;
    let t = &tex.title;
    if t.dimension != D3D12_RESOURCE_DIMENSION_TEXTURE2D.0 as u32 || t.samples > 1 || range.planes[0] != 0 || !matches!(texel_bytes(tex.format), 1 | 2 | 4 | 8 | 16) {
        return None;
    }
    let size = [(t.width as u32 >> range.mips[0]).max(1), (t.height >> range.mips[0]).max(1)];
    if story.picture.is_some_and(|picture| !super::targets::is_of_picture(size.map(u64::from), picture)) {
        return None;
    }
    let at = [0, 1].map(|i| ((size[i] as f32 * story.aim[i]) as u32).min(size[i] - 1));
    Some(Part { tex: tex.clone(), range, size, at })
}

/// Copies the texels of these parts, each to a place of its own.
///
/// # Safety
/// `list` is open and takes copies, and the parts are at home in it.
pub(super) unsafe fn take(list: &ID3D12GraphicsCommandList7, parts: &[Part]) -> Vec<Option<u32>> {
    let mut now = now();
    let Some(story) = now.as_mut() else { return vec![None; parts.len()] };
    let to = story.frames.last().cloned();
    let mut copy = |p: &Part| {
        let to = to.as_ref()?;
        if story.used == MOST {
            story.missed += 1;
            return None;
        }
        let place = story.used;
        story.used += 1;
        // SAFETY: a plain question.
        let format = unsafe { p.tex.resource.GetDesc() }.Format;
        let bytes = texel_bytes(p.tex.format);
        let end = |resource: &ID3D12Resource, kind, anonymous| D3D12_TEXTURE_COPY_LOCATION {
            // SAFETY: the copy borrows the resource for the call; nothing is counted or let go.
            pResource: unsafe { std::mem::transmute_copy(resource) },
            Type: kind,
            Anonymous: anonymous,
        };
        let footprint = D3D12_SUBRESOURCE_FOOTPRINT { Format: super::older::of_rows(format), Width: ROW / bytes, Height: ROWS, Depth: 1, RowPitch: ROW };
        let piece = D3D12_PLACED_SUBRESOURCE_FOOTPRINT { Offset: u64::from(place / IN_PIECE * ROW * ROWS), Footprint: footprint };
        let to = end(to, D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT, D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: piece });
        let part = p.range.mips[0] + p.range.slices[0] * p.tex.title.mips.max(1);
        let from = end(&p.tex.resource, D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX, D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: part });
        let [x, y] = p.at;
        let texel = D3D12_BOX { left: x, top: y, front: 0, right: x + 1, bottom: y + 1, back: 1 };
        // SAFETY: the caller's; each place is written once, and the buffer is kept until the card is through.
        unsafe { list.CopyTextureRegion(&to, place % IN_ROW * (PLACE / bytes), place % IN_PIECE / IN_ROW, 0, &from, Some(&texel)) };
        Some(place)
    };
    parts.iter().map(&mut copy).collect()
}

impl Before {
    pub(super) fn new(parts: Vec<Part>, places: Vec<Option<u32>>) -> Before {
        Before { parts, places }
    }
}

/// Writes a call down. `after`: the places [`take`] gave behind it.
pub(super) fn say(list: u64, before: &Before, after: &[Option<u32>], programs: String, call: String, reads: String) {
    let of = |((p, a), b): ((&Part, &Option<u32>), &Option<u32>)| Some(Seen { tex: p.tex.id, format: seen_as(&p.tex), size: p.size, places: [(*a)?, (*b)?] });
    let seen: Vec<Seen> = before.parts.iter().zip(&before.places).zip(after).filter_map(of).collect();
    if seen.is_empty() {
        return;
    }
    if let Some(story) = now().as_mut() {
        // (Within a list the calls are written down in the order they are made in.)
        let number = NEXT.fetch_add(1, Relaxed);
        story.lines.push(Line { frame: story.frames.len() - 1, list, number, programs, call, reads, seen });
    }
}

/// A name for a texture of the game's files, if calls are looked at: what it is stands at the end.
pub(super) fn file(t: &FileTexture) -> Option<String> {
    if !on() {
        return None;
    }
    let at = t.resource().as_raw() as usize;
    let mut now = now();
    let story = now.as_mut()?;
    let n = story.files.iter().position(|(f, _)| *f == at).unwrap_or_else(|| {
        // SAFETY: a plain question about a live resource.
        let d = unsafe { t.resource().GetDesc() };
        story.files.push((at, format!("{}x{}x{}, {} niveis, formato {}", d.Width, d.Height, d.DepthOrArraySize, d.MipLevels, d.Format.0)));
        story.files.len() - 1
    });
    Some(format!("file{n}"))
}

/// The format the texels are read in: the engine's, where the card's leaves it open.
fn seen_as(tex: &Tex) -> u32 {
    if super::decode::typeless(tex.format) { tex.title.format } else { tex.format }
}

/// A small float without a sign: five bits of exponent, `bits` of fraction.
fn small(v: u32, bits: u32) -> f32 {
    let (exponent, fraction) = (v >> bits & 31, (v & ((1 << bits) - 1)) as f32 / (1 << bits) as f32);
    match exponent {
        0 => fraction * 2f32.powi(-14),
        31 if fraction == 0.0 => f32::INFINITY,
        31 => f32::NAN,
        e => (1.0 + fraction) * 2f32.powi(e as i32 - 15),
    }
}

fn half(v: u16) -> f32 {
    let of = small(u32::from(v & 0x7fff), 10);
    if v & 0x8000 != 0 { -of } else { of }
}

/// A texel's channels. (Formats nobody draws a picture in stay words: `None`.)
fn channels(format: u32, b: &[u8; PLACE as usize]) -> Option<Vec<f32>> {
    let word = |i: usize| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
    let pair = |i: usize| u16::from_le_bytes([b[i], b[i + 1]]);
    let floats = |n: usize| (0..n).map(|i| f32::from_bits(word(4 * i))).collect();
    let halves = |n: usize| (0..n).map(|i| half(pair(2 * i))).collect();
    let shares = |n: usize| (0..n).map(|i| f32::from(pair(2 * i)) / 65535.0).collect();
    let parts = |n: usize| (0..n).map(|i| f32::from(b[i]) / 255.0).collect();
    Some(match format {
        1 | 2 => floats(4),
        9 | 10 => halves(4),
        11 => shares(4),
        15 | 16 => floats(2),
        23 | 24 => {
            let w = word(0);
            vec![(w & 1023) as f32 / 1023.0, (w >> 10 & 1023) as f32 / 1023.0, (w >> 20 & 1023) as f32 / 1023.0, (w >> 30) as f32 / 3.0]
        }
        26 => {
            let w = word(0);
            vec![small(w & 0x7ff, 6), small(w >> 11 & 0x7ff, 6), small(w >> 22, 5)]
        }
        27..=29 => parts(4),
        33 | 34 => halves(2),
        35 => shares(2),
        39..=41 => floats(1),
        48 | 49 => parts(2),
        53 | 54 => halves(1),
        56 => shares(1),
        60 | 61 | 65 => parts(1),
        87 | 90 | 91 => vec![f32::from(b[2]) / 255.0, f32::from(b[1]) / 255.0, f32::from(b[0]) / 255.0, f32::from(b[3]) / 255.0],
        _ => return None,
    })
}

/// A texel for people.
fn shown(format: u32, b: &[u8; PLACE as usize]) -> String {
    match channels(format, b) {
        Some(all) => format!("[{}]", all.iter().map(|v| format!("{v:.4}")).collect::<Vec<_>>().join(" ")),
        None => format!("0x{}", b.iter().take(texel_bytes(format) as usize).rev().map(|b| format!("{b:02x}")).collect::<String>()),
    }
}

/// What is odd about a change.
fn odd(format: u32, before: &[u8; PLACE as usize], after: &[u8; PLACE as usize]) -> &'static str {
    let (Some(before), Some(after)) = (channels(format, before), channels(format, after)) else { return "" };
    let whole = |all: &[f32]| all.iter().all(|v| v.is_finite());
    let black = |all: &[f32]| all.len() >= 3 && all[..3].iter().all(|v| *v == 0.0);
    if whole(&before) && !whole(&after) {
        "  <<< DEIXOU DE SER NUMERO"
    } else if !black(&before) && black(&after) {
        "  <<< FICOU PRETO"
    } else {
        ""
    }
}

impl Story {
    /// The texels of each frame. (The card is through with them.)
    fn texels(&self) -> Result<Vec<Vec<u8>>, String> {
        let read = |buffer: &ID3D12Resource| {
            let mut p = std::ptr::null_mut();
            // SAFETY: a readback buffer of that many bytes nothing writes to any more, mapped until they were copied.
            unsafe {
                buffer.Map(0, None, Some(&mut p)).map_err(err("reading a pixel's story"))?;
                let bytes = std::slice::from_raw_parts(p.cast::<u8>().cast_const(), (ROW * ROWS * PIECES) as usize).to_vec();
                buffer.Unmap(0, None);
                Ok(bytes)
            }
        };
        self.frames.iter().map(read).collect()
    }

    /// The story as text, in the order the card worked in.
    fn text(mut self) -> Result<String, String> {
        let texels = self.texels()?;
        let texel = |frame: usize, place: u32| -> [u8; PLACE as usize] {
            let from = (place * PLACE) as usize;
            texels[frame][from..from + PLACE as usize].try_into().expect("a place")
        };
        let order: HashMap<u64, usize> = self.ran.iter().enumerate().map(|(i, list)| (*list, i)).collect();
        let all = self.lines.len();
        self.lines.retain(|l| order.contains_key(&l.list));
        let lost = all - self.lines.len();
        self.lines.sort_by_key(|l| (l.frame, order[&l.list], l.number));

        let frames = self.frames.len();
        let mut told = String::new();
        // What changed the place, by programs and kind of texture (which is another one from frame to frame): in which frames.
        let mut who: BTreeMap<String, BTreeSet<usize>> = BTreeMap::new();
        let mut strange: BTreeMap<String, BTreeSet<usize>> = BTreeMap::new();
        let mut frame = usize::MAX;
        for l in &self.lines {
            if l.frame != frame {
                frame = l.frame;
                told.push_str(&format!("\n== QUADRO {}\n", frame + 1));
            }
            let mut changed = String::new();
            for s in &l.seen {
                let [before, after] = s.places.map(|place| texel(l.frame, place));
                if before == after {
                    continue;
                }
                let odd = odd(s.format, &before, &after);
                let what = format!("{} -> {}x{} formato {}", l.programs, s.size[0], s.size[1], s.format);
                if !odd.is_empty() {
                    strange.entry(format!("{what}{odd}")).or_default().insert(l.frame + 1);
                }
                who.entry(what).or_default().insert(l.frame + 1);
                changed.push_str(&format!(
                    "    tex{} {}x{} formato {}: {} -> {}{odd}\n",
                    s.tex, s.size[0], s.size[1], s.format, shown(s.format, &before), shown(s.format, &after)
                ));
            }
            if !changed.is_empty() {
                told.push_str(&format!("{}.{} {} {}\n{changed}    leu:{}\n", l.list, l.number, l.programs, l.call, l.reads));
            }
        }
        let listed = |of: &BTreeMap<String, BTreeSet<usize>>, wanted: &dyn Fn(usize) -> bool| {
            let lines: Vec<String> = of
                .iter()
                .filter(|(_, when)| wanted(when.len()))
                .map(|(what, when)| format!("  {what}\n    quadros: {}\n", when.iter().map(usize::to_string).collect::<Vec<_>>().join(" ")))
                .collect();
            if lines.is_empty() { "  nenhum\n".to_owned() } else { lines.concat() }
        };
        let mut text = format!(
            "INSPETOR DE PIXEL do Frankenstein {}\nPonto: {:.1}% da largura, {:.1}% da altura. Quadros seguidos: {frames}.\n",
            option_env!("SUSPECT_NATIVE_BUILD_ID").unwrap_or("dev"),
            self.aim[0] * 100.0,
            self.aim[1] * 100.0
        );
        text.push_str(&format!("Chamadas olhadas: {}. Pontos sem lugar: {}. Chamadas que a placa nao recebeu: {lost}.\n", self.lines.len(), self.missed));
        text.push_str("Nao aparecem aqui: profundidade, texturas com varias amostras, limpezas e copias.\n");
        text.push_str(&format!("\n== SO EM ALGUNS QUADROS (o que pisca costuma estar aqui)\n{}", listed(&who, &|n| n < frames)));
        text.push_str(&format!("\n== VALORES ESTRANHOS\n{}", listed(&strange, &|_| true)));
        text.push_str(&format!("\n== EM TODOS OS QUADROS\n{}", listed(&who, &|n| n == frames)));
        text.push_str(&told);
        if !self.files.is_empty() {
            text.push_str("\n== TEXTURAS DOS ARQUIVOS DO JOGO\n");
            self.files.iter().enumerate().for_each(|(n, (_, what))| text.push_str(&format!("  file{n}: {what}\n")));
        }
        Ok(text)
    }
}

/// For a test: looks at one frame, at a place of its own and in textures of any size.
#[cfg(test)]
pub(super) fn begin_at(device: &ID3D12Device, aim: [f32; 2]) {
    begin(device, PathBuf::new(), aim, None).unwrap();
}

/// There is one story at a time: a test that asks for one holds this.
#[cfg(test)]
pub(super) static ONE: Mutex<()> = Mutex::new(());

/// ... and what was found. (The card is through with it.)
#[cfg(test)]
pub(super) fn end() -> String {
    ON.store(false, Relaxed);
    FOLLOWS.store(false, Relaxed);
    let story = now().take().expect("one that was begun");
    story.text().unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(of: &[u8]) -> [u8; PLACE as usize] {
        let mut all = [0; PLACE as usize];
        all[..of.len()].copy_from_slice(of);
        all
    }

    #[test]
    fn texels_are_read_as_they_were_written() {
        assert_eq!(channels(28, &bytes(&[255, 0, 51, 255])), Some(vec![1.0, 0.0, 0.2, 1.0]));
        assert_eq!(channels(87, &bytes(&[255, 0, 51, 255])), Some(vec![0.2, 0.0, 1.0, 1.0]));
        // One, minus two, a half and the largest there is.
        let halves: Vec<u8> = [0x3c00u16, 0xc000, 0x3800, 0x7bff].iter().flat_map(|v| v.to_le_bytes()).collect();
        assert_eq!(channels(10, &bytes(&halves)), Some(vec![1.0, -2.0, 0.5, 65504.0]));
        // (One in each of the three: 15 as the exponent, and no fraction.)
        let one = 15u32 << 6 | 15 << 17 | 15 << 27;
        assert_eq!(channels(26, &bytes(&one.to_le_bytes())), Some(vec![1.0, 1.0, 1.0]));
        assert_eq!(channels(24, &bytes(&(1023u32 | 3 << 30).to_le_bytes())), Some(vec![1.0, 0.0, 0.0, 1.0]));
        assert_eq!(shown(42, &bytes(&[1, 2, 3, 4])), "0x04030201");
    }

    #[test]
    fn a_story_that_is_asked_for_ends_in_a_file() {
        let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(gpu) = crate::render::testgpu::Gpu::get() else { return };
        let path = std::env::temp_dir().join(format!("frankenstein-pixel-{}", std::process::id()));
        assert!(ask(&path) && !ask(&path), "one at a time");
        frame(&gpu.device);
        assert!(on() && !ask(&path));
        (1..KEPT).for_each(|_| frame(&gpu.device));
        assert!(on(), "the last frame is looked at too");
        frame(&gpu.device);
        assert!(!on() && FOLLOWS.load(Relaxed), "what was recorded may not have run yet");
        (0..WAITS).for_each(|_| frame(&gpu.device));
        assert!(now().is_none() && !ANY.load(Relaxed) && !FOLLOWS.load(Relaxed));
        let mut file = path.into_os_string();
        file.push("-pixel.txt");
        let began = std::time::Instant::now();
        let mut text = String::new();
        while !text.contains("EM TODOS") && began.elapsed().as_secs() < 20 {
            std::thread::sleep(std::time::Duration::from_millis(20));
            text = std::fs::read_to_string(&file).unwrap_or_default();
        }
        let _ = std::fs::remove_file(&file);
        assert!(text.contains(&format!("Quadros seguidos: {KEPT}.")), "{text}");
    }

    #[test]
    fn what_is_no_number_or_black_is_said() {
        let of = |v: [u16; 4]| bytes(&v.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>());
        let (fine, broken, endless, black) = (of([0x3c00; 4]), of([0x7e00, 0, 0, 0]), of([0x7c00, 0, 0, 0]), of([0, 0, 0, 0x3c00]));
        assert!(odd(10, &fine, &broken).contains("NUMERO") && odd(10, &fine, &endless).contains("NUMERO"));
        assert!(odd(10, &fine, &black).contains("PRETO"));
        assert_eq!([odd(10, &black, &fine), odd(10, &broken, &endless), odd(10, &black, &black)], ["", "", ""]);
    }
}