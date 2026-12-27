use crate::provider::Registry;
use crate::{providers, settings};
use hwax_protocol::{
    clamp_interval, DaemonSettings, DeviceInfo, ErrorCode, KernelStatus, SensorDescriptor, SensorId, ServerMessage, PROTOCOL_VERSION,
};
use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::mpsc::{self, error::TrySendError};
use tokio::sync::Notify;
use tracing::{debug, info};

pub type ClientId = u64;

struct ClientSub {
    sensors: HashSet<SensorId>,
    interval_ms: u64,
    next_due: Instant,
}

#[derive(Default)]
pub struct SubscriptionManager {
    clients: HashMap<ClientId, ClientSub>,
    refcount: HashMap<SensorId, usize>,
}

impl SubscriptionManager {
    /// Replaces the client's subscription; empty `sensors` pauses it.
    pub fn subscribe(&mut self, client: ClientId, sensors: HashSet<SensorId>, interval_ms: u64, now: Instant) {
        // A resubscribe may not poll sooner than MIN_INTERVAL_MS after the previous one (flooding would bypass the clamp).
        let next_due = self.clients.get(&client).map_or(now, |c| c.next_due.min(now + Duration::from_millis(hwax_protocol::MIN_INTERVAL_MS)));
        self.remove(client);
        if sensors.is_empty() {
            return;
        }
        for s in &sensors {
            *self.refcount.entry(s.clone()).or_default() += 1;
        }
        self.clients.insert(client, ClientSub { sensors, interval_ms: clamp_interval(interval_ms), next_due });
    }

    pub fn remove(&mut self, client: ClientId) {
        let Some(sub) = self.clients.remove(&client) else { return };
        for s in sub.sensors {
            if let Entry::Occupied(mut e) = self.refcount.entry(s) {
                *e.get_mut() -= 1;
                if *e.get() == 0 {
                    e.remove();
                }
            }
        }
    }

    /// Drops sensors missing from `known`, updating refcounts and removing clients left empty.
    pub fn retain_known(&mut self, known: &HashSet<SensorId>) {
        let refcount = &mut self.refcount;
        self.clients.retain(|_, sub| {
            sub.sensors.retain(|s| {
                let keep = known.contains(s);
                if !keep {
                    if let Some(n) = refcount.get_mut(s) {
                        *n -= 1;
                        if *n == 0 {
                            refcount.remove(s);
                        }
                    }
                }
                keep
            });
            !sub.sensors.is_empty()
        });
    }

    pub fn active_sensors(&self) -> HashSet<SensorId> {
        self.refcount.keys().cloned().collect()
    }

    pub fn next_deadline(&self) -> Option<Instant> {
        self.clients.values().map(|c| c.next_due).min()
    }

    /// Returns due clients with their sensors, plus the union to poll; reschedules them.
    pub fn take_due(&mut self, now: Instant) -> (Vec<(ClientId, Vec<SensorId>)>, HashSet<SensorId>) {
        let mut due = Vec::new();
        let mut union = HashSet::new();
        if self.next_deadline().is_none_or(|d| d > now) {
            return (due, union);
        }
        // Clients almost due join this poll and stay in phase with it: rate sensors (network, CPU/GPU load, power) are
        // deltas since the previous poll, so a second poll a few ms later would hand out noise on every tick.
        let horizon = now + Duration::from_millis(COALESCE_MS);
        for (&id, c) in self.clients.iter_mut().filter(|(_, c)| c.next_due <= horizon) {
            let iv = Duration::from_millis(c.interval_ms);
            c.next_due = if c.next_due > now { now + iv } else { c.next_due + iv };
            if c.next_due <= now {
                c.next_due = now + iv;
            }
            union.extend(c.sensors.iter().cloned());
            due.push((id, c.sensors.iter().cloned().collect()));
        }
        (due, union)
    }
}

const COALESCE_MS: u64 = hwax_protocol::MIN_INTERVAL_MS / 2;
const OUT_QUEUE: usize = 16;
pub const REFRESH_COOLDOWN: Duration = Duration::from_secs(3);

struct Client {
    tx: mpsc::Sender<ServerMessage>,
    ui: bool,
    /// UI that understands `diagnostics` (see `DIAGNOSTICS_QUERY`).
    diagnostics: bool,
    kicked: Arc<Notify>,
    catalog_changed: Arc<Notify>,
}

/// What a connection gets from `Hub::register`.
pub struct Registration {
    pub id: ClientId,
    pub tx: mpsc::Sender<ServerMessage>,
    pub rx: mpsc::Receiver<ServerMessage>,
    /// External access was switched off: close the connection. Apart from `rx`, which may be full if the client is stalled.
    pub kicked: Arc<Notify>,
    /// The sensor set changed: send `catalog_update`. Not queued in `rx`, where a full queue would lose it for good;
    /// changes a slow client has not picked up yet merge into one.
    pub catalog_changed: Arc<Notify>,
}

struct Catalog {
    descriptors: Vec<SensorDescriptor>,
    devices: Vec<DeviceInfo>,
    known: HashSet<SensorId>,
    kernel_status: KernelStatus,
    diagnostics: Vec<String>,
}

struct HubState {
    subs: SubscriptionManager,
    sinks: HashMap<ClientId, Client>,
    settings: DaemonSettings,
    /// Pending PawnIO on/off, applied by the poller thread (it owns the providers).
    pawnio_request: Option<bool>,
    /// Pending hardware re-probe, applied by the poller thread.
    refresh_requested: bool,
    last_refresh: Option<Instant>,
    shutdown: bool,
}

pub struct Hub {
    state: Mutex<HubState>,
    wake: Condvar,
    next_id: AtomicU64,
    catalog: RwLock<Catalog>,
}

fn access_disabled() -> ServerMessage {
    ServerMessage::Error { code: ErrorCode::AccessDisabled, message: "External access is disabled in HWAX settings".into() }
}

impl Hub {
    pub fn new(descriptors: Vec<SensorDescriptor>, kernel_status: KernelStatus, settings: DaemonSettings) -> Self {
        let known = descriptors.iter().map(|d| d.id.clone()).collect();
        Hub {
            state: Mutex::new(HubState {
                subs: SubscriptionManager::default(),
                sinks: HashMap::new(),
                settings,
                pawnio_request: None,
                refresh_requested: false,
                last_refresh: None,
                shutdown: false,
            }),
            wake: Condvar::new(),
            next_id: AtomicU64::new(1),
            catalog: RwLock::new(Catalog { descriptors, devices: Vec::new(), known, kernel_status, diagnostics: Vec::new() }),
        }
    }

    fn lock(&self) -> MutexGuard<'_, HubState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn catalog(&self) -> std::sync::RwLockReadGuard<'_, Catalog> {
        self.catalog.read().unwrap_or_else(|e| e.into_inner())
    }

    pub fn register(&self, ui: bool, diagnostics: bool) -> Registration {
        let (tx, rx) = mpsc::channel(OUT_QUEUE);
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (kicked, catalog_changed) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
        let client = Client { tx: tx.clone(), ui, diagnostics, kicked: kicked.clone(), catalog_changed: catalog_changed.clone() };
        self.lock().sinks.insert(id, client);
        Registration { id, tx, rx, kicked, catalog_changed }
    }

    pub fn unregister(&self, id: ClientId) {
        let mut st = self.lock();
        st.subs.remove(id);
        st.sinks.remove(&id);
        self.wake.notify_all();
    }

    /// Queues a hardware re-probe on the poller thread unless one is pending or on cooldown.
    pub fn request_refresh(&self) -> bool {
        let mut st = self.lock();
        let now = Instant::now();
        if st.refresh_requested || st.last_refresh.is_some_and(|t| now.duration_since(t) < REFRESH_COOLDOWN) {
            return false;
        }
        st.refresh_requested = true;
        st.last_refresh = Some(now);
        self.wake.notify_all();
        true
    }

    #[cfg(test)]
    pub(crate) fn refresh_requested(&self) -> bool {
        self.lock().refresh_requested
    }

    /// Queues one more message for every client; false once all queues are full.
    #[cfg(test)]
    pub(crate) fn fill_queues(&self) -> bool {
        let m = self.status_message();
        self.lock().sinks.values().filter(|c| c.tx.try_send(m.clone()).is_ok()).count() > 0
    }

    /// The poller's scheduling step at `now`, then a consistency check of the subscription bookkeeping.
    #[cfg(test)]
    pub(crate) fn step_and_check(&self, now: Instant) {
        let mut st = self.lock();
        let (due, union) = st.subs.take_due(now);
        assert!(due.iter().all(|(_, s)| s.iter().all(|id| union.contains(id))));
        let mut counted = HashMap::new();
        for (id, c) in &st.subs.clients {
            assert!(st.sinks.contains_key(id), "subscription of a client that left");
            assert!((hwax_protocol::MIN_INTERVAL_MS..=hwax_protocol::MAX_INTERVAL_MS).contains(&c.interval_ms));
            assert!(!c.sensors.is_empty());
            for s in &c.sensors {
                assert!(self.catalog().known.contains(s), "unknown sensor kept: {s}");
                *counted.entry(s.clone()).or_insert(0usize) += 1;
            }
        }
        assert_eq!(counted, st.subs.refcount);
        assert!(st.subs.next_deadline().is_none_or(|d| d > now), "still due after take_due");
    }

    pub fn shutdown(&self) {
        self.lock().shutdown = true;
        self.wake.notify_all();
    }

    pub fn settings(&self) -> DaemonSettings {
        self.lock().settings
    }

    /// Applies, persists and broadcasts a settings change (UI clients get `settings`).
    pub fn set_settings(&self, external_access: Option<bool>, pawnio_enabled: Option<bool>) {
        let mut st = self.lock();
        let old = st.settings;
        let new = DaemonSettings {
            external_access: external_access.unwrap_or(old.external_access),
            pawnio_enabled: pawnio_enabled.unwrap_or(old.pawnio_enabled),
        };
        if new != old {
            st.settings = new;
            settings::save(&new);
            info!(?new, "settings changed");
        }
        for c in st.sinks.values() {
            if c.ui {
                let _ = c.tx.try_send(ServerMessage::Settings(new));
            } else if old.external_access && !new.external_access {
                c.kicked.notify_one();
            }
        }
        if new.pawnio_enabled != old.pawnio_enabled {
            st.pawnio_request = Some(new.pawnio_enabled);
            self.wake.notify_all();
        }
    }

    pub fn access_disabled_message(&self) -> ServerMessage {
        access_disabled()
    }

    pub fn status_message(&self) -> ServerMessage {
        ServerMessage::Status { version: PROTOCOL_VERSION.to_string(), kernel_status: self.catalog().kernel_status.clone() }
    }

    pub fn sensors_list(&self) -> ServerMessage {
        let cat = self.catalog();
        ServerMessage::SensorsListResult { sensors: cat.descriptors.clone(), devices: cat.devices.clone() }
    }

    /// Device ports and probe report of the current sensor set.
    pub fn set_probe_info(&self, devices: Vec<DeviceInfo>, diagnostics: Vec<String>) {
        let mut cat = self.catalog.write().unwrap_or_else(|e| e.into_inner());
        (cat.devices, cat.diagnostics) = (devices, diagnostics);
    }

    pub fn diagnostics_message(&self) -> ServerMessage {
        ServerMessage::Diagnostics { lines: self.catalog().diagnostics.clone() }
    }

    /// What a client is sent after a sensor set change: the latest status and list, the report to the UI.
    pub fn catalog_update(&self, id: ClientId) -> Vec<ServerMessage> {
        let report = self.lock().sinks.get(&id).is_some_and(|c| c.diagnostics);
        let mut out = vec![self.status_message(), self.sensors_list()];
        if report {
            out.push(self.diagnostics_message());
        }
        out
    }

    /// New sensor set after a provider change: replace it and tell every client.
    pub(crate) fn set_catalog(
        &self,
        descriptors: Vec<SensorDescriptor>,
        devices: Vec<DeviceInfo>,
        kernel_status: KernelStatus,
        diagnostics: Vec<String>,
    ) {
        let known = descriptors.iter().map(|d| d.id.clone()).collect();
        *self.catalog.write().unwrap_or_else(|e| e.into_inner()) =
            Catalog { descriptors, devices, known, kernel_status, diagnostics };
        for c in self.lock().sinks.values() {
            c.catalog_changed.notify_one();
        }
    }

    /// Subscribes to the known ids; returns an error message listing unknown ones, if any.
    pub fn subscribe(&self, id: ClientId, sensors: Vec<SensorId>, interval_ms: u64) -> Option<ServerMessage> {
        let (known, unknown): (Vec<_>, Vec<_>) = {
            let cat = self.catalog();
            sensors.into_iter().partition(|s| cat.known.contains(s))
        };
        let known: HashSet<_> = known.into_iter().collect();
        {
            let mut st = self.lock();
            st.subs.subscribe(id, known, interval_ms, Instant::now());
            debug!(client = id, active = st.subs.active_sensors().len(), "subscription updated");
        }
        self.wake.notify_all();
        (!unknown.is_empty()).then(|| {
            let mut list: Vec<_> = unknown.iter().take(10).map(String::as_str).collect();
            if unknown.len() > 10 {
                list.push("...");
            }
            ServerMessage::Error { code: ErrorCode::UnknownSensor, message: format!("Unknown sensor ids: {}", list.join(", ")) }
        })
    }
}

/// Runs on the poller thread.
fn apply_pawnio(hub: &Hub, registry: &mut Registry, enable: bool) {
    if enable {
        for n in providers::PAWNIO_PROVIDERS {
            if !registry.has(n) {
                registry.add(providers::pawnio(n).expect("known provider"));
            }
        }
    } else {
        for n in providers::PAWNIO_PROVIDERS {
            registry.remove(n);
        }
        providers::pawnio_disabled();
    }
    let kernel = providers::kernel_status();
    info!(?kernel, sensors = registry.descriptors().len(), "PawnIO {}", if enable { "enabled" } else { "disabled" });
    hub.set_catalog(registry.descriptors().to_vec(), registry.devices(), kernel, providers::report::lines(enable));
}

/// Runs on the poller thread.
fn refresh_hardware(hub: &Hub, registry: &mut Registry, pawnio_enabled: bool) {
    // Release old provider handles (PDH/disk/NVAPI/PawnIO/ADLX/IGCL) before re-probing.
    *registry = Registry::probe_all(Vec::new());
    providers::report::clear();
    *registry = Registry::probe_all(providers::all(pawnio_enabled));
    if !pawnio_enabled {
        providers::pawnio_disabled();
    }
    let kernel = providers::kernel_status();
    let known: HashSet<SensorId> = registry.descriptors().iter().map(|d| d.id.clone()).collect();
    {
        let mut st = hub.lock();
        st.subs.retain_known(&known);
    }
    info!(?kernel, sensors = registry.descriptors().len(), "hardware refreshed");
    hub.set_catalog(registry.descriptors().to_vec(), registry.devices(), kernel, providers::report::lines(pawnio_enabled));
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// Blocking loop owning all providers; polls only sensors of clients whose interval is due.
pub fn run_poller(hub: &Hub, mut registry: Registry) {
    loop {
        let (due, requested, sinks) = {
            let mut st = hub.lock();
            loop {
                if st.shutdown {
                    return;
                }
                if let Some(enable) = st.pawnio_request.take() {
                    drop(st);
                    apply_pawnio(hub, &mut registry, enable);
                    st = hub.lock();
                    continue;
                }
                if st.refresh_requested {
                    st.refresh_requested = false;
                    let pawnio_enabled = st.settings.pawnio_enabled;
                    drop(st);
                    refresh_hardware(hub, &mut registry, pawnio_enabled);
                    st = hub.lock();
                    continue;
                }
                let now = Instant::now();
                st = match st.subs.next_deadline() {
                    None => hub.wake.wait(st).unwrap_or_else(|e| e.into_inner()),
                    Some(d) if d > now => hub.wake.wait_timeout(st, d - now).unwrap_or_else(|e| e.into_inner()).0,
                    Some(_) => break,
                };
            }
            let (due, requested) = st.subs.take_due(Instant::now());
            let sinks: HashMap<_, _> =
                due.iter().filter_map(|(id, _)| st.sinks.get(id).map(|c| (*id, c.tx.clone()))).collect();
            (due, requested, sinks)
        };
        let values = registry.poll(&requested);
        let ts_ms = now_ms();
        for (id, sensors) in due {
            let Some(sink) = sinks.get(&id) else { continue };
            let values: BTreeMap<_, _> =
                sensors.into_iter().filter_map(|s| values.get(&s).map(|v| (s, *v))).collect();
            if let Err(TrySendError::Full(_)) = sink.try_send(ServerMessage::Tick { ts_ms, values }) {
                debug!(client = id, "slow client, tick dropped");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::{HardwareProvider, Readings};
    use hwax_protocol::{SensorCategory, SensorUnit};
    use std::cell::Cell;
    use std::rc::Rc;

    struct Mock {
        ids: Vec<&'static str>,
        polls: Rc<Cell<u32>>,
    }

    impl HardwareProvider for Mock {
        fn name(&self) -> &'static str {
            "mock"
        }
        fn probe(&mut self) -> anyhow::Result<Vec<SensorDescriptor>> {
            Ok(self
                .ids
                .iter()
                .map(|id| SensorDescriptor {
                    id: id.to_string(),
                    device: "dev".into(),
                    name: id.to_string(),
                    category: SensorCategory::Cpu,
                    unit: SensorUnit::Percent,
                    min_expected: 0.0,
                    max_expected: 100.0,
                })
                .collect())
        }
        fn poll(&mut self, requested: &[SensorId]) -> Readings {
            self.polls.set(self.polls.get() + 1);
            requested.iter().map(|id| (id.clone(), 1.0)).collect()
        }
    }

    fn set(ids: &[&str]) -> HashSet<SensorId> {
        ids.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn providers_polled_only_when_subscribed() {
        let (pa, pb) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
        let mut reg = Registry::probe_all(vec![
            Box::new(Mock { ids: vec!["a.0.x", "a.0.y"], polls: pa.clone() }),
            Box::new(Mock { ids: vec!["b.0.z"], polls: pb.clone() }),
            Box::new(Mock { ids: vec![], polls: Rc::default() }),
        ]);
        assert_eq!(reg.descriptors().len(), 3);
        let mut m = SubscriptionManager::default();
        let t0 = Instant::now();

        assert!(m.next_deadline().is_none());
        assert!(reg.poll(&m.take_due(t0).1).is_empty());
        assert_eq!((pa.get(), pb.get()), (0, 0));

        m.subscribe(1, set(&["a.0.x"]), 10, t0);
        let (due, req) = m.take_due(t0);
        assert_eq!(due.len(), 1);
        let vals = reg.poll(&req);
        assert_eq!(vals.keys().collect::<Vec<_>>(), vec!["a.0.x"]);
        assert_eq!((pa.get(), pb.get()), (1, 0));
        assert_eq!(m.next_deadline(), Some(t0 + Duration::from_millis(250)));

        m.subscribe(2, set(&["a.0.x", "b.0.z"]), 1000, t0);
        assert_eq!(m.refcount["a.0.x"], 2);
        m.remove(2);
        assert_eq!(m.active_sensors(), set(&["a.0.x"]));
        assert!(m.take_due(t0).1.is_empty());

        m.subscribe(1, HashSet::new(), 1000, t0);
        assert!(m.active_sensors().is_empty());
        assert!(m.next_deadline().is_none());
        reg.poll(&m.take_due(t0 + Duration::from_secs(60)).1);
        assert_eq!((pa.get(), pb.get()), (1, 0));
    }

    #[test]
    fn report_reaches_only_clients_that_understand_it() {
        let hub = Hub::new(Vec::new(), KernelStatus::Active { driver: "pawnio".into() }, DaemonSettings::default());
        let plugin = hub.register(false, false).id;
        let old_ui = hub.register(true, false).id;
        let ui = hub.register(true, true).id;
        hub.set_catalog(Vec::new(), Vec::new(), KernelStatus::Active { driver: "pawnio".into() }, vec!["CPU: x".into()]);
        let report = ServerMessage::Diagnostics { lines: vec!["CPU: x".into()] };
        assert_eq!(hub.catalog_update(plugin).len(), 2);
        assert!(!hub.catalog_update(old_ui).contains(&report));
        assert_eq!(hub.catalog_update(ui).last(), Some(&report));
    }

    #[test]
    fn request_refresh_rate_limits() {
        let hub = Hub::new(Vec::new(), KernelStatus::Active { driver: "pawnio".into() }, DaemonSettings::default());
        assert!(hub.request_refresh());
        assert!(hub.refresh_requested());
        assert!(!hub.request_refresh());
    }

    #[test]
    fn out_of_phase_clients_are_polled_together() {
        // Rate sensors are deltas since the previous poll: a second poll a few ms later reads noise.
        let mut m = SubscriptionManager::default();
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        m.subscribe(1, set(&["net"]), 1000, t0);
        m.take_due(t0);
        m.subscribe(2, set(&["net"]), 1000, t0 + ms(5));
        m.take_due(t0 + ms(5));
        let mut last = t0 + ms(5);
        for _ in 0..5 {
            let now = m.next_deadline().unwrap();
            assert!(now.duration_since(last) >= ms(hwax_protocol::MIN_INTERVAL_MS / 2), "polled {:?} apart", now - last);
            assert_eq!(m.take_due(now).0.len(), 2);
            last = now;
        }
    }

    #[test]
    fn retain_known_prunes_vanished_sensors() {
        let mut m = SubscriptionManager::default();
        let t0 = Instant::now();
        m.subscribe(1, set(&["a", "b"]), 1000, t0);
        m.subscribe(2, set(&["b", "c"]), 1000, t0);
        m.subscribe(3, set(&["c"]), 500, t0);

        m.retain_known(&set(&["a", "b"]));
        assert_eq!(m.active_sensors(), set(&["a", "b"]));
        assert_eq!(m.refcount.get("a"), Some(&1));
        assert_eq!(m.refcount.get("b"), Some(&2));
        assert!(!m.refcount.contains_key("c"));
        assert!(!m.clients.contains_key(&3));
        assert_eq!(m.clients[&1].sensors, set(&["a", "b"]));
        assert_eq!(m.clients[&2].sensors, set(&["b"]));
        assert_eq!(m.next_deadline(), Some(t0));

        m.retain_known(&set(&[]));
        assert!(m.active_sensors().is_empty());
        assert!(m.refcount.is_empty());
        assert!(m.clients.is_empty());
        assert!(m.next_deadline().is_none());
    }
}
