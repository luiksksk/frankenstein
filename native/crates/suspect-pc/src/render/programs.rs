//! The pipelines of the engine's pipeline objects ([`super::pipelines`] has them by description).
//!
//! The engine draws with an object of its device's; what it described when it created the object was written down then
//! ([`super::device::described`]). An object's address is used again when it is gone, so the description decides: another one at the same address
//! is another pipeline.
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Condvar, LazyLock, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

use super::ahead::{Drawn, Wanted};
use super::card::{self, Radeon};
use super::created;
use super::desc::Pipeline;
use super::fast::Map;
use super::flat::Front;
use super::light;
use super::pipelines::{Made, Pipelines};
use super::slow::{self, On};

/// After so many turns what was drawn with in them is written down ([`Drawn::lately`]).
const LATELY: u32 = 120;

/// How many of the pipelines this PC drew with a start makes, where so many may stay ([`super::pipelines::kept_with`]). The rest of the room is for what is
/// new. A PC with 32 GB or more leaves a sixteenth: one that had drawn with 6,661 left 517 of them out, and in play each came from disk while a frame waited
/// for it, up to 17 of them behind each other. One with less memory leaves a quarter: each takes 0.3 to 0.5 MB of it.
/// `nearly_all`: it has that much, and [`nearly_all`].
fn at_start(most: usize, nearly_all: bool) -> usize {
    if !nearly_all { most * 3 / 4 } else { most * 15 / 16 }
}

/// `SUSPECT_NATIVE_PC_RENDER_START_MOST=0`: a PC with 32 GB leaves a quarter of the room too.
fn nearly_all() -> bool {
    static ON: LazyLock<bool> = LazyLock::new(|| {
        let on = std::env::var("SUSPECT_NATIVE_PC_RENDER_START_MOST").map_or(true, |v| v.trim() != "0");
        if !on {
            tracing::info!("PC renderer: a start makes three quarters of the pipelines that may stay, whatever memory the PC has (SUSPECT_NATIVE_PC_RENDER_START_MOST=0)");
        }
        on
    });
    *ON
}

/// What the engine's object stands for.
pub(crate) struct Program {
    of: Pipeline,
    /// The engine's words for it.
    words: Arc<[u8]>,
    /// As drawn as a rule, and the form that leaves out pixels of each four ([`super::engine::quad_pixels`]).
    whole: Arc<Made>,
    quad: OnceLock<Arc<Made>>,
    /// What runs before either, where the card has no mesh shaders ([`super::flat`]).
    pub(super) front: Option<Front>,
    /// The raw form of a dispatch behind the reflections ([`super::rr::raw`]).
    raw: Option<Arc<Made>>,
    pub(crate) samples: u32,
    pub(crate) sample_mask: u32,
    /// Which of the passes a player can leave out it is of ([`light::part_of`]).
    light: u8,
    /// What of ours follows it while rays find nothing.
    pub(crate) role: Option<super::recorder::estimate::Role>,
    /// Each of its draws waits for the one before it ([`in_turn`]).
    pub(crate) in_turn: bool,
    /// Its dispatches are held to what a card may be given ([`super::runaway`]).
    pub(crate) bounded: bool,
    /// Each of its dispatches stands between two full barriers ([`super::rays::far`]).
    pub(crate) alone: bool,
}

/// The mesh program of the plants a car throws up in a field.
const PLANTS_THROWN_UP: u64 = 0xb092_3317_5cb8_6373;

/// Whether the draws of `of` go one after the other: those of [`PLANTS_THROWN_UP`] on an RX 7000 under Windows, where they are reported to have stopped
/// an RX 7900 XT. The picture is the same. `SUSPECT_NATIVE_PLANTS_IN_TURN`: `0` never, `1` on any card. (origin: NOTICE.md)
fn in_turn(of: &Pipeline) -> bool {
    static SWITCH: OnceLock<Option<bool>> = OnceLock::new();
    let asked = *SWITCH.get_or_init(|| match std::env::var("SUSPECT_NATIVE_PLANTS_IN_TURN").ok()?.trim() {
        "0" => Some(false),
        "1" => Some(true),
        _ => None,
    });
    of.mesh == Some(PLANTS_THROWN_UP) && asked.unwrap_or_else(|| card::radeon() == Some(Radeon::Rdna3) && !crate::panels::on_wine())
}

/// The words the engine described an object with.
pub(crate) type Describe = Box<dyn Fn(usize) -> Option<Arc<[u8]>> + Send + Sync>;

/// What the draws of a frame's scene may wait (`SUSPECT_NATIVE_PC_RENDER_SCENE_WAIT=<ms>`; `all`: as long as any other). One that is on disk is there
/// within two milliseconds; what has to be compiled takes a tenth of a second and more, on an older processor with others beside it a whole one, and
/// the picture stood still that long for each.
fn scene_waits(asked: Option<&str>) -> Option<Duration> {
    match asked.map(str::trim) {
        Some("all") => None,
        asked => Some(Duration::from_millis(asked.and_then(|n| n.parse().ok()).unwrap_or(8))),
    }
}

/// The pipeline of a dispatch's raw form ([`super::pack::Pack::with_raw`]).
fn raw_form(of: &Pipeline) -> Pipeline {
    Pipeline { compute: of.compute.map(super::pack::raw_of), ..of.clone() }
}

type Known = (Arc<[u8]>, Option<Arc<Program>>);

pub(crate) struct Programs {
    pub(crate) pipelines: Pipelines,
    /// Whether a compute program has a raw form.
    has_raw: Box<dyn Fn(u64) -> bool + Send + Sync>,
    describe: Describe,
    by_object: RwLock<Map<usize, Known>>,
    /// Draws wait this long for a pipeline that is not made yet; then they are left out.
    wait: Duration,
    /// What the draws of one frame's scene wait together at the most for pipelines that are not made yet. `None`: as long as any other draw.
    scene_waits: Option<Duration>,
    /// The turn some of them waited in last (above), and how many microseconds they did then.
    scene_waited: AtomicU64,
    /// The list of what is drawn with, for the next start.
    drawn: Option<Drawn>,
    pub(crate) counts: Counts,
    failed: Mutex<Vec<String>>,
    /// What draws wait for: those met beside it are asked for on a thread of its own ([`Self::bring_beside`]).
    waited_for: (Mutex<Vec<Wanted>>, Condvar),
}

#[derive(Default)]
pub(crate) struct Counts {
    objects: AtomicU64,
    /// Objects nobody described, or whose description says something new.
    unknown: AtomicU64,
    /// Draws and dispatches left out because their pipeline was not there yet, and because there never will be one.
    pub(crate) late: AtomicU64,
    pub(crate) without: AtomicU64,
    /// Of the late ones, those of the scene: the next frames draw them again.
    scene_late: AtomicU64,
    waited_us: AtomicU64,
    /// Made because a draw waited for one that earlier runs met beside them.
    beside: AtomicU64,
    /// Threads whose draw waits now.
    standing: AtomicU64,
}

impl Program {
    /// Whether what it draws has a place in the depth: a thing, and not something laid over the whole picture.
    pub(crate) fn is_a_thing(&self) -> bool {
        use windows::Win32::Graphics::Direct3D12::D3D12_COMPARISON_FUNC_ALWAYS;
        self.of.graphics.as_ref().is_some_and(|g| g.depth.DepthEnable.as_bool() && g.depth.DepthFunc != D3D12_COMPARISON_FUNC_ALWAYS)
    }

    /// Its programs' hashes: compute, vertex, pixel.
    pub(super) fn hashes(&self) -> [Option<u64>; 3] {
        [self.of.compute, self.of.vertex, self.of.pixel]
    }

    /// Its programs' hashes, for people.
    pub(crate) fn names(&self) -> String {
        let of = &self.of;
        let mut names: Vec<String> = Vec::new();
        for (stage, hash) in [("cs", of.compute), ("ms", of.mesh), ("vs", of.vertex), ("ps", of.pixel)] {
            names.extend(hash.map(|h| format!("{stage}={h:016x}")));
        }
        names.join(" ")
    }
}

impl Programs {
    pub(crate) fn new(pipelines: Pipelines, describe: Describe, wait: Duration) -> Programs {
        Programs { pipelines, has_raw: Box::new(|_| false), describe, by_object: RwLock::default(), wait, scene_waits: scene_waits(std::env::var("SUSPECT_NATIVE_PC_RENDER_SCENE_WAIT").ok().as_deref()), scene_waited: AtomicU64::new(0), drawn: None, counts: Counts::default(), failed: Mutex::default(), waited_for: Default::default() }
    }

    /// With the raw forms of `pack`.
    pub(crate) fn with_raw_of(self, pack: Arc<super::pack::Pack>) -> Programs {
        Programs { has_raw: Box::new(move |hash| pack.has_raw(hash, super::desc::Stage::Compute)), ..self }
    }

    /// Writes down from now on what is drawn with.
    pub(crate) fn noted_in(self, drawn: Option<Drawn>) -> Programs {
        Programs { drawn, ..self }
    }

    /// Makes what was drawn with in earlier runs, the first of `before` first, and leaves room for what is new. (Behind what a draw waits for.)
    pub(crate) fn ahead(&self, before: &[Wanted]) {
        for (of, quad) in before.iter().take(at_start(self.pipelines.most(), super::pipelines::much_memory() && nearly_all())) {
            drop(self.pipelines.front(of, false));
            drop(self.pipelines.prepare(of, *quad));
        }
    }

    /// Makes what runs usually draw with ([`super::usual`]), as far as the room of [`Self::ahead`] goes, behind the `before` of this PC's own runs.
    /// How many that are.
    pub(crate) fn usual(&self, lists: &[std::path::PathBuf], before: &[Wanted]) -> usize {
        let room = (self.pipelines.most() * 3 / 4).saturating_sub(before.len());
        let mut all = super::usual::wanted(lists, before);
        // (One that is not on disk would be compiled beside the game. That is for the step before play.)
        all.retain(|(of, quad)| self.pipelines.missing(of, *quad).is_ok_and(|(what, _)| what == super::pipelines::Missing::Nothing));
        all.truncate(room);
        for (of, quad) in &all {
            drop(self.pipelines.front(of, false));
            drop(self.pipelines.prepare(of, *quad));
        }
        all.len()
    }

    /// Has the driver compile what is in this PC's own list ([`super::met`]) and not kept yet: some pipelines more after each run. How many that were.
    pub(crate) fn keep(&self, list: &Path) -> usize {
        let all = created::pipelines(list).unwrap_or_default();
        all.iter().filter(|of| self.pipelines.keep(of, false) == Ok(true)).count()
    }

    /// A turn of the pipelines is over ([`Pipelines::turn`]). Now and then it is written down what was drawn with lately.
    ///
    /// # Safety
    /// As there.
    pub(crate) unsafe fn turn(&self, through: &dyn Fn(Instant) -> bool) {
        // SAFETY: the caller's.
        let now = unsafe { self.pipelines.turn(through) };
        if now.is_multiple_of(LATELY)
            && let Some(d) = &self.drawn
        {
            d.lately(&self.pipelines.wanted_since(now - LATELY));
        }
    }

    fn note(&self, of: &Pipeline, quad: bool, words: &[u8]) {
        if let Some(d) = &self.drawn {
            d.note(of, quad, words);
        }
    }

    /// What an API object of the engine's draws with. `None`: nobody knows it.
    pub(crate) fn of(&self, object: usize) -> Option<Arc<Program>> {
        let words = (self.describe)(object)?;
        if let Some((w, p)) = self.by_object.read().unwrap_or_else(|e| e.into_inner()).get(&object)
            && Arc::ptr_eq(w, &words)
        {
            return p.clone();
        }
        let program = match created::pipeline(&words) {
            Ok(of) => {
                let whole = self.pipelines.get(&of, false);
                let front = self.pipelines.front(&of, true);
                self.note(&of, false, &words);
                // (Not noted: the list is of what the engine described.)
                let raw = of.compute.filter(|&hash| (self.has_raw)(hash)).map(|_| self.pipelines.get(&raw_form(&of), false));
                let (samples, sample_mask) = of.graphics.as_ref().map_or((1, 1), |g| (g.samples.Count.max(1), g.sample_mask));
                self.counts.objects.fetch_add(1, Relaxed);
                let light = light::part_of(&of);
                Some(Arc::new(Program { light, role: super::recorder::estimate::role_of(&of), bounded: super::runaway::bounds(of.compute), alone: super::rays::far::gathers(of.compute), in_turn: in_turn(&of), of, words: words.clone(), whole, front, quad: OnceLock::new(), raw, samples, sample_mask }))
            }
            Err(why) => {
                self.counts.unknown.fetch_add(1, Relaxed);
                self.say(&format!("a pipeline's description: {why}"));
                None
            }
        };
        self.by_object.write().unwrap_or_else(|e| e.into_inner()).insert(object, (words, program.clone()));
        program
    }

    /// The pipeline to draw with now. `None`: not yet, or never (counted), or the player wants none of it.
    pub(crate) fn ready<'a>(&self, p: &'a Program, quad: bool) -> Option<&'a Arc<Made>> {
        self.ready_for(p, quad, &|| false)
    }

    /// The same for a draw. `of_scene`: whether it is of a thing in the picture, which every frame draws anew: then hardly anything waits for it, and
    /// it is there some frames later.
    pub(crate) fn ready_for<'a>(&self, p: &'a Program, quad: bool, of_scene: &dyn Fn() -> bool) -> Option<&'a Arc<Made>> {
        if light::left_out(p.light) {
            return None;
        }
        // (Until it is made, and if it never is, the usual one goes on.)
        if let Some(raw) = p.raw.as_ref().filter(|_| super::rr::raw()) {
            if self.pipelines.want(raw) {
                static SAID: std::sync::Once = std::sync::Once::new();
                SAID.call_once(|| tracing::info!("Ray Reconstruction: the programs behind the reflections run in their raw forms"));
                return Some(raw);
            }
            if raw.failed().is_none() {
                // (Its state may have gone while nobody wanted it.)
                let _ = self.pipelines.get(&raw_form(&p.of), false);
            }
        }
        let with_mask = || {
            self.note(&p.of, true, &p.words);
            self.pipelines.get(&p.of, true)
        };
        let made = if quad { p.quad.get_or_init(with_mask) } else { &p.whole };
        // (Both are asked for before the one or the other is waited for.)
        let there = self.pipelines.want(made);
        if let Some(front) = &p.front
            && !self.is_there(&front.made, &|| {
                drop(self.pipelines.front(&p.of, true));
                self.ask_beside(&p.of, quad);
            }, of_scene)
        {
            return None;
        }
        let again = || {
            drop(self.pipelines.get(&p.of, quad));
            self.ask_beside(&p.of, quad);
        };
        (there || self.is_there(made, &again, of_scene)).then_some(made)
    }

    /// Whether a pipeline a draw wants is made, or is while that waits for it. `again` asks for it once more.
    fn is_there(&self, made: &Made, again: &dyn Fn(), of_scene: &dyn Fn() -> bool) -> bool {
        if self.pipelines.want(made) {
            return true;
        }
        if let Some(why) = made.failed() {
            self.counts.without.fetch_add(1, Relaxed);
            self.say(why);
            return false;
        }
        // (It may only have been asked for ahead of its time, or its state went because nobody wanted it for long: now it is wanted.)
        again();
        if let Some(of) = made.stuck() {
            self.counts.late.fetch_add(1, Relaxed);
            self.say(&format!("{of}: the driver has been compiling it for more than half a minute; what it draws is left out until it is there"));
            return false;
        }
        let began = Instant::now();
        self.counts.standing.fetch_add(1, Relaxed);
        let most = self.scene_waits.filter(|&all| all < self.wait && of_scene()).map(|all| all.saturating_sub(self.waited_for_scene()));
        let there = !self.wait.is_zero() && made.wait(most.unwrap_or(self.wait)).is_some();
        self.counts.standing.fetch_sub(1, Relaxed);
        self.counts.waited_us.fetch_add(began.elapsed().as_micros() as u64, Relaxed);
        slow::spent(On::Programs, began.elapsed());
        if most.is_some() {
            self.scene_did_wait(began.elapsed());
            if !there && made.failed().is_none() {
                self.counts.late.fetch_add(1, Relaxed);
                self.counts.scene_late.fetch_add(1, Relaxed);
                return false;
            }
        }
        if !there {
            // (Whoever asks only once would else never hear why.)
            made.failed().inspect(|why| self.say(why));
            if let Some(of) = made.failed().is_none().then(|| made.of()).flatten() {
                self.say(&format!("{of}: not there after {:.1} s", began.elapsed().as_secs_f32()));
            }
            self.counts.late.fetch_add(1, Relaxed);
        }
        there
    }

    /// How long the draws of this frame's scene have waited, all together.
    fn waited_for_scene(&self) -> Duration {
        let (turn, waited) = (self.pipelines.turn_now(), self.scene_waited.load(Relaxed));
        Duration::from_micros(if (waited >> 32) as u32 == turn { waited & u64::from(u32::MAX) } else { 0 })
    }

    fn scene_did_wait(&self, long: Duration) {
        let turn = u64::from(self.pipelines.turn_now());
        let long = (long.as_micros() as u64).min(1 << 24);
        let _ = self.scene_waited.fetch_update(Relaxed, Relaxed, |was| Some(if was >> 32 == turn { was + long } else { turn << 32 | long }));
    }

    /// A draw waits for a pipeline. To look at more than a hundred beside it takes a while, so the draw only says which one it is.
    fn ask_beside(&self, of: &Pipeline, quad: bool) {
        /// More than that at once are left out: they lie beside each other anyway.
        const MOST: usize = 64;
        if self.drawn.is_none() || self.wait.is_zero() {
            return;
        }
        let mut asked = self.waited_for.0.lock().unwrap_or_else(|e| e.into_inner());
        if asked.len() < MOST {
            asked.push((of.clone(), quad));
            self.waited_for.1.notify_one();
        }
    }

    /// Asks for what lies beside those that draws waited for since the last time.
    pub(crate) fn bring_beside(&self) {
        let asked = std::mem::take(&mut *self.waited_for.0.lock().unwrap_or_else(|e| e.into_inner()));
        asked.iter().for_each(|(of, quad)| self.beside(of, *quad));
    }

    /// [`Self::bring_beside`] whenever there is something: what one thread does.
    pub(crate) fn beside_work(&self) {
        loop {
            let asked = self.waited_for.0.lock().unwrap_or_else(|e| e.into_inner());
            drop(self.waited_for.1.wait_while(asked, |asked| asked.is_empty()).unwrap_or_else(|e| e.into_inner()));
            self.bring_beside();
        }
    }

    /// A draw waits for a pipeline: has those made that earlier runs met beside it. Only what is kept on disk: whoever has no more than the one to
    /// compile gets the processor for that.
    fn beside(&self, of: &Pipeline, quad: bool) {
        let kept = |of: &Pipeline, quad: bool| self.pipelines.missing(of, quad).is_ok_and(|(what, _)| what == super::pipelines::Missing::Nothing);
        let Some(drawn) = self.drawn.as_ref().filter(|_| !self.wait.is_zero()) else { return };
        let mut others = drawn.beside(of, quad, self.pipelines.turn_now(), super::pipelines::STAYS).peekable();
        if others.peek().is_some() && kept(of, quad) {
            others.filter(|(of, quad)| kept(of, *quad)).for_each(|(of, quad)| {
                self.counts.beside.fetch_add(1, Relaxed);
                drop(self.pipelines.prepare(of, *quad));
            });
        }
    }

    fn say(&self, why: &str) {
        let mut f = self.failed.lock().unwrap_or_else(|e| e.into_inner());
        if f.len() < 40 && !f.iter().any(|w| w == why) {
            tracing::warn!(why, "PC renderer: a pipeline that will not draw");
            f.push(why.to_owned());
        }
    }

    pub(crate) fn waiting(&self) -> u64 {
        self.pipelines.stats().waiting
    }

    /// How draws wait, for the player ([`crate::panels::building`]).
    pub(super) fn waits(&self) -> crate::panels::building::Counts {
        let s = self.pipelines.stats();
        let [standing, waited] = [&self.counts.standing, &self.counts.waited_us].map(|n| n.load(Relaxed));
        crate::panels::building::Counts { standing, waited, compiled: s.made.saturating_sub(s.from_disk), loaded: s.from_disk }
    }

    /// Draws left out until their pipeline was there, and pipelines made.
    pub(super) fn late(&self) -> u64 {
        self.counts.late.load(Relaxed)
    }

    pub(super) fn made(&self) -> u64 {
        self.pipelines.stats().made
    }

    pub(crate) fn line(&self) -> String {
        let (c, s) = (&self.counts, self.pipelines.stats());
        let n = |v: &AtomicU64| v.load(Relaxed);
        format!(
            "pipelines: {} objects of the engine's ({} not understood), {} made in {:.0} ms of threads (longest {:.0} ms), {} of them from disk in {:.0} ms, {} gone again ({} \
             may stay), {} waiting, {} failed; \
             {} draws left out until theirs is there ({} of things in the picture), {} for good; waited {} ms; {} root signatures; {}; {} drawn with so far, in all runs; {} asked for beside one a draw waited for",
            n(&c.objects),
            n(&c.unknown),
            s.made,
            s.milliseconds,
            s.longest_milliseconds,
            s.from_disk,
            s.from_disk_milliseconds,
            s.gone,
            self.pipelines.most(),
            s.waiting,
            s.failed,
            n(&c.late),
            n(&c.scene_late),
            n(&c.without),
            n(&c.waited_us) / 1000,
            s.signatures,
            self.pipelines.kept(),
            self.drawn.as_ref().map_or(0, Drawn::len),
            n(&c.beside)
        )
    }
}

#[cfg(test)]
mod tests {
    use super::at_start;
    use crate::render::pipelines::kept_with;

    #[test]
    fn a_start_makes_nearly_all_that_a_pc_with_32_gb_drew_with() {
        let of = |nearly_all| [32, 64].map(|gb: u64| at_start(kept_with(gb << 30, 0), nearly_all));
        assert_eq!((of(true), of(false)), ([7_680, 15_360], [6_144, 12_288]));
        // 16 GB, most of it free: as many stay, three quarters of them come at the start.
        assert_eq!(at_start(kept_with(16 << 30, 12 << 30), false), 6_144);
    }
}
