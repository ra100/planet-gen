//! Live link to Blender: the add-on connects to the running app and gets new
//! maps of the planet whenever it changes.
//!
//! The app listens on this computer only and leaves its port, with a key that a
//! client must send first, in a file that only the user can read. Messages are
//! lines of JSON. The maps themselves are files of a small export in a temporary
//! folder; Blender takes a copy, so a folder only has to last until the next one.
//!
//! All of this runs on threads and a GPU device of its own. The app's window can
//! be hidden or busy without holding up the maps, and the maps never hold up the
//! preview.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::export::{self, ExportConfig, ExportLayers, ExportProgress};
use crate::gpu::GpuContext;
use crate::planet_file::PlanetFile;
use crate::rivers::MeshCache;
use crate::scene;
use crate::weather::DEFAULT_WEATHER_RESOLUTION;

/// Heights of the maps that Blender can ask for; the first is the quick one.
pub const SIZES: [u32; 3] = [1024, 2048, 4096];
/// Raised when an add-on for the former version cannot talk to the app.
const PROTOCOL: u32 = 1;
const FOLDER_PREFIX: &str = "planet-gen-live-";
const LONGEST_LINE: u64 = 4096;
const GREETING_TIMEOUT: Duration = Duration::from_secs(5);
/// Messages are short, so one that does not fit in the socket's buffer for this
/// long means that Blender has stopped reading.
const SEND_TIMEOUT: Duration = Duration::from_secs(30);

/// What the app shows about the link.
#[derive(Debug, Clone, PartialEq)]
pub enum LinkStatus {
    /// Nobody has connected.
    Waiting,
    /// Connected and up to date, with the height of the last maps.
    Current(u32),
    /// Connected, but the app or Blender needs the GPU for something else.
    Paused,
    /// The running step of the maps on their way.
    Working(String),
    Failed(String),
}

/// A message from Blender. Fields that are absent change nothing.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Request {
    key: Option<String>,
    /// Height of the maps in pixels.
    size: Option<u32>,
    /// Blender is rendering and wants the GPU to itself.
    busy: Option<bool>,
}

/// A message to Blender.
#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
enum Message<'a> {
    Welcome { protocol: u32, app: &'a str },
    Working { step: &'a str },
    Maps(Maps<'a>),
    Failed { reason: &'a str },
}

#[derive(Debug, Serialize)]
struct Maps<'a> {
    folder: &'a Path,
    size: u32,
    /// Whether the planet has clouds. Without them there are no cloud maps.
    clouds: bool,
    seconds: f32,
    /// Sea level in the units of `height.exr` (1 unit is 5 km).
    sea_level: f32,
    radius_km: f32,
    planet: &'a PlanetFile,
}

/// Where Blender finds the app.
#[derive(Debug, Serialize, Deserialize)]
struct Address {
    port: u16,
    key: String,
    /// Folder of the maps.
    folder: PathBuf,
}

struct State {
    planet: Option<PlanetFile>,
    /// Counts the planets shown, so that a client knows which one it has.
    revision: u64,
    size: u32,
    connected: bool,
    /// The app is closing.
    closed: bool,
    app_busy: bool,
    blender_busy: bool,
    status: LinkStatus,
    /// Stops the maps being made.
    cancel: Arc<AtomicBool>,
}

impl State {
    /// The maps being made are not wanted any more.
    fn drop_work(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

struct Shared {
    state: Mutex<State>,
    changed: Condvar,
    repaint: egui::Context,
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn set_status(&self, status: LinkStatus) {
        let mut state = self.state();
        if state.status != status {
            state.status = status;
            drop(state);
            self.repaint.request_repaint();
        }
    }
}

/// The app's end of the link. It listens until it is dropped.
pub struct Bridge {
    shared: Arc<Shared>,
    address: PathBuf,
    port: u16,
    folder: PathBuf,
}

impl Bridge {
    /// Starts to listen, and leaves the address where the add-on looks for it.
    pub fn start(repaint: &egui::Context, meshes: MeshCache) -> Result<Self, String> {
        let folder = user_folder().ok_or("no folder for user data")?;
        Self::start_in(&folder, repaint, meshes)
    }

    fn start_in(
        user_folder: &Path,
        repaint: &egui::Context,
        meshes: MeshCache,
    ) -> Result<Self, String> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(|e| e.to_string())?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let key = random_name()?;
        let address = user_folder.join("blender-link.json");
        remove_leftovers(&address);
        let folder = std::env::temp_dir().join(format!("{FOLDER_PREFIX}{}", random_name()?));
        create_private_folder(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
        write_address(
            &address,
            &Address {
                port,
                key: key.clone(),
                folder: folder.clone(),
            },
        )
        .map_err(|e| format!("{}: {e}", address.display()))?;
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                planet: None,
                revision: 0,
                size: SIZES[0],
                connected: false,
                closed: false,
                app_busy: false,
                blender_busy: false,
                status: LinkStatus::Waiting,
                cancel: Arc::default(),
            }),
            changed: Condvar::new(),
            repaint: repaint.clone(),
        });
        let mut maker = MapMaker {
            gpu: None,
            meshes,
            folder: folder.clone(),
            made: 0,
            sent: None,
            old: Vec::new(),
        };
        let listening = Arc::clone(&shared);
        std::thread::Builder::new()
            .name("blender link".to_owned())
            .spawn(move || {
                for stream in listener.incoming() {
                    if listening.state().closed {
                        return;
                    }
                    let result = stream
                        .map_err(|e| e.to_string())
                        .and_then(|stream| serve(&listening, &mut maker, stream, &key));
                    if let Err(error) = result {
                        log::warn!("Blender link closed: {error}");
                    }
                    // Its memory is of no use until Blender comes back.
                    maker.gpu = None;
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            shared,
            address,
            port,
            folder,
        })
    }

    /// Makes Blender follow `planet`. Cheap when its maps are the same.
    pub fn show(&self, planet: &PlanetFile) {
        let mut state = self.shared.state();
        if state
            .planet
            .as_ref()
            .is_some_and(|shown| same_maps(shown, planet))
        {
            return;
        }
        state.planet = Some(planet.clone());
        state.revision += 1;
        state.drop_work();
        self.shared.changed.notify_all();
    }

    /// Keeps the GPU free while the app needs all of it.
    pub fn set_app_busy(&self, busy: bool) {
        let mut state = self.shared.state();
        if state.app_busy != busy {
            state.app_busy = busy;
            if busy {
                state.drop_work();
            }
            self.shared.changed.notify_all();
        }
    }

    pub fn status(&self) -> LinkStatus {
        self.shared.state().status.clone()
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        {
            let mut state = self.shared.state();
            state.closed = true;
            state.drop_work();
        }
        self.shared.changed.notify_all();
        // Wakes the thread if it waits for a client.
        let _ = TcpStream::connect((Ipv4Addr::LOCALHOST, self.port));
        // Another app may have started since and left its own address.
        let ours = read_address(&self.address).is_some_and(|address| address.port == self.port);
        if ours {
            let _ = std::fs::remove_file(&self.address);
        }
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

fn read_address(path: &Path) -> Option<Address> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

/// Deletes the maps of an app that was stopped before it could do so itself.
fn remove_leftovers(address: &Path) {
    let Some(former) = read_address(address) else {
        return;
    };
    let is_map_folder = former
        .folder
        .file_name()
        .is_some_and(|name| name.to_string_lossy().starts_with(FOLDER_PREFIX));
    // It may be running next to this one.
    let is_running = TcpStream::connect((Ipv4Addr::LOCALHOST, former.port)).is_ok();
    if is_map_folder && !is_running {
        let _ = std::fs::remove_dir_all(former.folder);
    }
}

/// Settings that change how the app draws a planet but none of its maps.
fn same_maps(a: &PlanetFile, b: &PlanetFile) -> bool {
    /// Below this insolation (Earth is 1) no rock melts under the star (1350 K at
    /// noon, `rk_magma` in rocky.wgsl), so where the star stands does not matter.
    const MELTING: f32 = 137.0;
    let mut a = a.clone();
    let insolation = |file: &PlanetFile| {
        let distance = scene::planet_params(file).sunlike_distance_au();
        1.0 / (distance * distance)
    };
    if insolation(b) > MELTING && scene::star_direction(&a) != scene::star_direction(b) {
        return false;
    }
    a.light_azimuth = b.light_azimuth;
    a.light_elevation = b.light_elevation;
    a.exposure = b.exposure;
    a.lens_glare = b.lens_glare;
    a.height_scale = b.height_scale;
    a.show_atmosphere = b.show_atmosphere;
    a.show_ao = b.show_ao;
    a.show_water = b.show_water;
    a.show_ice = b.show_ice;
    a.show_biomes = b.show_biomes;
    a.show_clouds = b.show_clouds;
    a.show_cloud_shadows = b.show_cloud_shadows;
    a.show_cities = b.show_cities;
    a.cloud_opacity = b.cloud_opacity;
    a.cloud_detail = b.cloud_detail;
    a.ring_inner = b.ring_inner;
    a.ring_outer = b.ring_outer;
    a.ring_tilt = b.ring_tilt;
    a.ring_opacity = b.ring_opacity;
    a.aurora = b.aurora;
    a.high_layers = b.high_layers;
    a.haze = b.haze;
    a.haze_tint = b.haze_tint;
    a.city_light_hue = b.city_light_hue;
    a.planet_name.clone_from(&b.planet_name);
    crate::history::same_planet(&a, b)
}

/// Talks to one client until it leaves.
fn serve(
    shared: &Shared,
    maker: &mut MapMaker,
    stream: TcpStream,
    key: &str,
) -> Result<(), String> {
    let text = |e: std::io::Error| e.to_string();
    stream
        .set_read_timeout(Some(GREETING_TIMEOUT))
        .map_err(text)?;
    stream.set_write_timeout(Some(SEND_TIMEOUT)).map_err(text)?;
    let mut reader = BufReader::new(stream.try_clone().map_err(text)?);
    let greeting = read_request(&mut reader)?.ok_or("no greeting")?;
    if greeting.key.as_deref() != Some(key) {
        return Err("a client without the right key".to_owned());
    }
    stream.set_read_timeout(None).map_err(text)?;
    {
        let mut state = shared.state();
        state.connected = true;
        state.blender_busy = false;
        apply(&mut state, &greeting);
    }
    send(
        &stream,
        &Message::Welcome {
            protocol: PROTOCOL,
            app: env!("CARGO_PKG_VERSION"),
        },
    )?;
    let result = std::thread::scope(|scope| {
        scope.spawn(|| {
            while let Ok(Some(request)) = read_request(&mut reader) {
                apply(&mut shared.state(), &request);
                shared.changed.notify_all();
            }
            let mut state = shared.state();
            state.connected = false;
            state.drop_work();
            shared.changed.notify_all();
        });
        let result = send_maps_while_connected(shared, maker, &stream);
        // Ends the reading thread too.
        let _ = stream.shutdown(std::net::Shutdown::Both);
        result
    });
    shared.set_status(LinkStatus::Waiting);
    result
}

fn apply(state: &mut State, request: &Request) {
    if let Some(size) = request.size.filter(|size| SIZES.contains(size))
        && size != state.size
    {
        state.size = size;
        state.drop_work();
    }
    if let Some(busy) = request.busy {
        state.blender_busy = busy;
        if busy {
            state.drop_work();
        }
    }
}

fn send_maps_while_connected(
    shared: &Shared,
    maker: &mut MapMaker,
    stream: &TcpStream,
) -> Result<(), String> {
    // Revision and size that Blender has, or that failed and need not be tried again.
    let mut done = None;
    loop {
        let (planet, wanted, cancel) = {
            let mut state = shared.state();
            loop {
                if !state.connected || state.closed {
                    return Ok(());
                }
                let wanted = (state.revision, state.size);
                let paused = state.app_busy || state.blender_busy;
                if done != Some(wanted) && paused {
                    drop(state);
                    shared.set_status(LinkStatus::Paused);
                    state = shared.state();
                } else if done != Some(wanted)
                    && let Some(planet) = state.planet.clone()
                {
                    state.cancel = Arc::default();
                    break (planet, wanted, Arc::clone(&state.cancel));
                }
                // Looks again now and then, since a change could have come while
                // the status was set.
                let (next, _) = shared
                    .changed
                    .wait_timeout(state, Duration::from_millis(500))
                    .unwrap_or_else(PoisonError::into_inner);
                state = next;
            }
        };
        let started = Instant::now();
        let result = maker.make(&planet, wanted.1, &cancel, |step| {
            shared.set_status(LinkStatus::Working(step.to_owned()));
            // A client that has left is noticed by the reading thread.
            let _ = send(stream, &Message::Working { step });
        });
        if cancel.load(Ordering::Relaxed) {
            maker.old.extend(result.ok());
            continue;
        }
        done = Some(wanted);
        match result {
            Ok(folder) => {
                let derived = scene::derived(&planet);
                let seconds = started.elapsed().as_secs_f32();
                log::info!("maps for Blender, {} px high: {seconds:.2} s", wanted.1);
                shared.set_status(LinkStatus::Current(wanted.1));
                send(
                    stream,
                    &Message::Maps(Maps {
                        folder: &folder,
                        size: wanted.1,
                        clouds: scene::has_clouds(&planet, &derived),
                        seconds,
                        sea_level: scene::terrain_sea_level(&derived, planet.water_loss),
                        radius_km: derived.radius_km,
                        planet: &planet,
                    }),
                )?;
                maker.old.extend(maker.sent.replace(folder));
            }
            Err(reason) => {
                log::error!("no maps for Blender: {reason}");
                send(stream, &Message::Failed { reason: &reason })?;
                shared.set_status(LinkStatus::Failed(reason));
            }
        }
    }
}

/// Reads one line, or `None` at the end.
fn read_request(reader: &mut BufReader<TcpStream>) -> Result<Option<Request>, String> {
    let mut line = String::new();
    let length = reader
        .take(LONGEST_LINE)
        .read_line(&mut line)
        .map_err(|e| e.to_string())?;
    if length == 0 {
        return Ok(None);
    }
    serde_json::from_str(&line)
        .map(Some)
        .map_err(|e| format!("a message that is not understood: {e}"))
}

fn send(mut stream: &TcpStream, message: &Message<'_>) -> Result<(), String> {
    let mut line = serde_json::to_vec(message).map_err(|e| e.to_string())?;
    line.push(b'\n');
    stream.write_all(&line).map_err(|e| e.to_string())
}

/// Exports the maps on a GPU device of its own.
struct MapMaker {
    gpu: Option<GpuContext>,
    meshes: MeshCache,
    folder: PathBuf,
    /// Number of the last folder of maps.
    made: u64,
    /// The maps that Blender heard of last and may still be reading.
    sent: Option<PathBuf>,
    /// Folders that go before the next maps are made.
    old: Vec<PathBuf>,
}

impl MapMaker {
    /// Writes the maps of `planet` into a new folder. `on_step` hears the name
    /// of every step as it begins.
    fn make(
        &mut self,
        planet: &PlanetFile,
        size: u32,
        cancel: &AtomicBool,
        on_step: impl Fn(&str) + Send + Sync,
    ) -> Result<PathBuf, String> {
        for folder in self.old.drain(..) {
            let _ = std::fs::remove_dir_all(folder);
        }
        self.made += 1;
        let name = self.made.to_string();
        let gpu = match self.gpu.take() {
            Some(gpu) => gpu,
            None => GpuContext::new().map_err(|e| e.to_string())?,
        };
        let config = live_config(planet, size, &self.folder, &name, self.meshes.clone());
        let result = std::thread::scope(|scope| {
            let (progress_tx, progress_rx) = std::sync::mpsc::channel();
            scope.spawn(move || {
                let mut labels = Vec::new();
                let mut last = None;
                for progress in progress_rx {
                    match progress {
                        ExportProgress::Plan(steps) => labels = steps,
                        ExportProgress::Progress { step, .. } if last != Some(step) => {
                            last = Some(step);
                            if let Some(step) = labels.get(step) {
                                on_step(&step.label);
                            }
                        }
                        _ => {}
                    }
                }
            });
            // Running out of GPU memory panics inside wgpu; the app goes on.
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let derived = scene::derived(planet);
                export::run_export(
                    &gpu,
                    &config,
                    &scene::planet_params(planet),
                    &derived,
                    planet.continental_scale,
                    planet.water_loss,
                    scene::terrain_params(planet, &derived),
                    &progress_tx,
                    cancel,
                )
            }))
        });
        let result = result.unwrap_or_else(|_| Err("the GPU could not make the maps".to_owned()));
        // After a failure the next maps start on a fresh device.
        if result.is_ok() || cancel.load(Ordering::Relaxed) {
            self.gpu = Some(gpu);
        }
        if result.is_err() {
            self.old.push(self.folder.join(name));
        }
        result
    }
}

/// The maps that the add-on's live planet reads.
fn live_config(
    planet: &PlanetFile,
    size: u32,
    folder: &Path,
    name: &str,
    river_meshes: MeshCache,
) -> ExportConfig {
    let derived = scene::derived(planet);
    let sea_level = scene::sea_level(&derived, planet.water_loss);
    ExportConfig {
        face_resolution: size,
        tile_size: export::TILE_SIZE.min(size),
        output_dir: folder.to_owned(),
        planet_name: name.to_owned(),
        river_valleys: planet.river_valleys,
        glaciers: planet.glaciers,
        layers: ExportLayers {
            height: true,
            albedo: true,
            ao: false,
            normals: false,
            roughness: true,
            water_mask: false,
            clouds: scene::has_clouds(planet, &derived),
            emission: true,
            cloud_reconstruction: false,
            cloud_drivers: false,
        },
        weather: scene::weather_snapshot(planet, &derived, DEFAULT_WEATHER_RESOLUTION, sea_level),
        night_lights: planet.night_lights,
        albedo_ao: None,
        cloud_thin_lift: planet.cloud_thin_lift,
        cloud_synthesis: planet.cloud_synthesis,
        storm_intensity: planet.storm_intensity,
        lava_glow: planet.lava_glow,
        star_direction: scene::star_direction(planet),
        river_meshes,
    }
}

/// The folder where app and add-on meet; `blender_addon/live.py` looks in the
/// same one.
fn user_folder() -> Option<PathBuf> {
    let base = if cfg!(target_os = "windows") {
        PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
    } else {
        PathBuf::from(std::env::var_os("HOME")?).join(".cache")
    };
    Some(base.join("planet-gen"))
}

fn random_name() -> Result<String, String> {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes).map_err(|e| e.to_string())?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

fn create_private_folder(path: &Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(path)
}

/// Replaces the address in one step, readable by this user only.
fn write_address(path: &Path, address: &Address) -> std::io::Result<()> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let unfinished = path.with_extension(format!("{}.tmp", std::process::id()));
    let _ = std::fs::remove_file(&unfinished);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(&unfinished)?;
    file.write_all(&serde_json::to_vec(address)?)?;
    drop(file);
    std::fs::rename(&unfinished, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Client(BufReader<TcpStream>);

    impl Client {
        fn connect(bridge: &Bridge, key: Option<&str>) -> Self {
            let json = std::fs::read(&bridge.address).expect("an address");
            let address: Address = serde_json::from_slice(&json).expect("a valid address");
            let stream = TcpStream::connect((Ipv4Addr::LOCALHOST, address.port)).expect("the app");
            stream
                .set_read_timeout(Some(Duration::from_secs(300)))
                .expect("a timeout");
            let mut client = Self(BufReader::new(stream));
            let key = key.unwrap_or(&address.key);
            client.send(&format!(r#"{{"key":"{key}"}}"#));
            client
        }

        fn send(&mut self, message: &str) {
            writeln!(self.0.get_mut(), "{message}").expect("a listening app");
        }

        fn next(&mut self) -> Option<serde_json::Value> {
            let mut line = String::new();
            // A closed connection can end in an error or in an empty read.
            self.0.read_line(&mut line).ok().filter(|&n| n > 0)?;
            Some(serde_json::from_str(&line).expect("a line of JSON"))
        }

        fn maps(&mut self) -> serde_json::Value {
            loop {
                let mut message = self.next().expect("the app stays connected");
                assert!(message.get("failed").is_none(), "{message}");
                if let Some(maps) = message.get_mut("maps") {
                    return maps.take();
                }
            }
        }
    }

    fn bridge(name: &str) -> (Bridge, PathBuf) {
        let folder = std::env::temp_dir().join(format!("bridge-{name}-{}", std::process::id()));
        let bridge = Bridge::start_in(&folder, &egui::Context::default(), MeshCache::default())
            .expect("a free port");
        (bridge, folder)
    }

    #[test]
    fn maps_of_a_killed_app_are_deleted_but_not_those_of_a_running_one() {
        let (running, folder) = bridge("leftovers");
        let (second, _) = bridge("leftovers");
        assert!(running.folder.exists());
        // An address that nobody listens at any more.
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("a free port");
        let port = listener.local_addr().expect("an address").port();
        drop(listener);
        let left = folder.join(format!("{FOLDER_PREFIX}left"));
        std::fs::create_dir_all(&left).expect("a folder");
        let address = Address {
            port,
            key: String::new(),
            folder: left.clone(),
        };
        write_address(&second.address, &address).expect("an address file");
        let (_third, _) = bridge("leftovers");
        assert!(!left.exists());
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn only_a_client_with_the_key_is_let_in() {
        let (bridge, folder) = bridge("key");
        assert_eq!(Client::connect(&bridge, Some("guess")).next(), None);
        let welcome = Client::connect(&bridge, None).next().expect("a welcome");
        assert_eq!(welcome["welcome"]["protocol"], PROTOCOL);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |path| {
                std::fs::metadata(path)
                    .expect("exists")
                    .permissions()
                    .mode()
            };
            assert_eq!(mode(&bridge.address) & 0o077, 0);
            assert_eq!(mode(&bridge.folder) & 0o077, 0);
        }
        let live = bridge.folder.clone();
        drop(bridge);
        assert!(!live.exists() && !folder.join("blender-link.json").exists());
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn only_settings_that_change_a_map_count_as_a_change() {
        let earth = crate::presets::preset_file("EARTH");
        let mut turned = earth.clone();
        turned.light_azimuth += 1.0;
        turned.zoom = 4.0;
        turned.aurora = 1.0;
        assert!(same_maps(&earth, &turned));
        for change in [
            |file: &mut PlanetFile| file.seed += 1,
            |file: &mut PlanetFile| file.cloud_coverage += 0.1,
            |file: &mut PlanetFile| file.night_lights += 0.5,
        ] {
            let mut changed = earth.clone();
            change(&mut changed);
            assert!(!same_maps(&earth, &changed));
        }
        // The magma ocean follows the star.
        let lava = crate::presets::preset_file("LAVA WORLD");
        let mut turned = lava.clone();
        turned.light_azimuth += 1.0;
        assert!(!same_maps(&lava, &turned));
    }

    #[test]
    fn preview_gpu_a_changed_planet_reaches_a_connected_client() {
        let (bridge, folder) = bridge("maps");
        let mut planet = crate::presets::preset_file("MOON");
        bridge.show(&planet);
        let mut client = Client::connect(&bridge, None);
        let first = client.maps();
        let path = PathBuf::from(first["folder"].as_str().expect("a path"));
        for map in ["albedo.png", "roughness.png", "height.exr", "emission.exr"] {
            assert!(path.join(map).exists(), "{map}");
        }
        assert!(first["clouds"] == false && !path.join("cloud_density.exr").exists());
        assert_eq!(bridge.status(), LinkStatus::Current(SIZES[0]));
        // Nothing comes while Blender renders, and the newest planet after that.
        client.send(r#"{"busy":true}"#);
        while !bridge.shared.state().blender_busy {
            std::thread::yield_now();
        }
        planet.seed += 1;
        bridge.show(&planet);
        planet.seed += 1;
        bridge.show(&planet);
        client.send(r#"{"busy":false}"#);
        let second = client.maps();
        assert_eq!(second["planet"]["seed"], planet.seed);
        assert_ne!(second["folder"], first["folder"]);
        drop(client);
        while bridge.status() != LinkStatus::Waiting {
            std::thread::sleep(Duration::from_millis(10));
        }
        drop(bridge);
        let _ = std::fs::remove_dir_all(folder);
    }
}
