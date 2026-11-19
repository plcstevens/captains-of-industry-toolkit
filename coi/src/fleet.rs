//! Dynamic fleet, stage (a) — sensing + recommendations only
//! (dev/DYNAMIC-FLEET-DESIGN.md §3, SPEC Addendum XXXII).
//!
//! Pure logic over CoiBridge 0.6.7's `/coi/v1/fleet` payload:
//! parse the payload, join it against the storages / designations
//! / deposits payloads, and score each Mine Control Tower for a
//! bounded-dispatcher recommendation. Stage A NEVER applies
//! anything — a recommendation is a type+count suggestion with a
//! written evidence string, rendered on the /fleet page.
//!
//! Policy (the design's §3, reduced to the signals stage (a) can
//! actually prove):
//!   * Demand = excavators dwelling in `WaitingForTruck`
//!     (state age at/over the dwell threshold, or the state seen
//!     in two consecutive polls), weighted by bucket capacity.
//!   * Supply = assigned trucks idle with no true job across two
//!     consecutive polls (refuelling trucks never count), and
//!     the free pool above its reserve.
//!   * Vetoes, not scores: a full sink, unknown sink headroom,
//!     and zero attributed remaining work all block an add.
//!   * Hysteresis: the add threshold sits strictly above the
//!     remove condition (starvation score exactly 0); a tower in
//!     the dead band is left alone and the page says why.
//!   * Suppression rules stand in for stage (b)'s move bounds:
//!     a per-(tower, proto, direction) cooldown in evaluations, a
//!     per-evaluation recommendation ceiling, minimum dwell for
//!     trucks that arrived since the last poll, and the
//!     hand-touched rule — a tower whose truck count rose
//!     outside this tool stops receiving removal recommendations
//!     for the session.
//!   * Fail-closed: a paused game, an absent payload, or two
//!     polls at the same sim step yield no actionable
//!     recommendation — observation only.
//!
//! Deliberately NOT in stage (a): the design's throughput-balance
//! term (target trucks from haul/load cycle times). A haul cycle
//! is not measurable from the payloads the bridge serves today;
//! inventing one would violate the evidence rule. Demand here is
//! dwell evidence only, and every recommendation says so.

use serde_json::Value;
use std::collections::{HashMap, HashSet};

// ---------------------------------------------------------------------------
// Config — coi.toml [fleet]
// ---------------------------------------------------------------------------

/// The dispatcher's bounds (design §3.4). Defaults are the
/// design's; every value is overridable in coi.toml `[fleet]`
/// with the same flat `key = value` minimal-parser style as the
/// other sections.
#[derive(Debug, Clone, PartialEq)]
pub struct FleetConfig {
    /// Free trucks (per proto) the dispatcher never recommends
    /// taking — general logistics keeps breathing room.
    pub reserve_free: i64,
    /// `WaitingForTruck` dwell, in sim steps (10 steps = 1 game
    /// second), at which an excavator counts as starving on a
    /// single poll. Default 200 steps = 20 game-seconds (design
    /// §3.1).
    pub dwell_steps: i64,
    /// Starvation score at which an add is indicated. One T2
    /// excavator (bucket 20) starving scores exactly 1.0.
    pub add_threshold: f64,
    /// Evaluations a repeated recommendation for the same
    /// (tower, proto, direction) stays suppressed after being
    /// shown once.
    pub cooldown_evals: u64,
    /// Recommendation ceiling per evaluation, all towers.
    pub max_recos_per_eval: usize,
    /// Stage A.5 activity tracking: sim steps with no true job,
    /// no movement and no cargo change before a vehicle counts
    /// as idle. Default 600 steps = 60 game-seconds.
    pub idle_threshold_steps: i64,
    /// Stage A.5: minimum observations of a vehicle before an
    /// idle spell can be asserted — a single poll never
    /// convicts. Default 3.
    pub min_idle_polls: u64,
    /// Stage A.5: a poll gap longer than this (in sim steps)
    /// inside an idle spell breaks its continuity — the spell
    /// is reported as unproven, never silently counted.
    /// Default 1800 steps = 3 game-minutes.
    pub max_gap_steps: i64,
}

impl Default for FleetConfig {
    fn default() -> Self {
        FleetConfig {
            reserve_free: 2,
            dwell_steps: 200,
            add_threshold: 1.0,
            cooldown_evals: 2,
            max_recos_per_eval: 2,
            idle_threshold_steps: 600,
            min_idle_polls: 3,
            max_gap_steps: 1800,
        }
    }
}

pub fn parse_fleet_toml(text: &str) -> FleetConfig {
    let mut cfg = FleetConfig::default();
    let mut in_fleet = false;
    for raw in text.lines() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.starts_with('[') {
            in_fleet = line == "[fleet]";
            continue;
        }
        if in_fleet {
            if let Some((key, val)) = line.split_once('=') {
                let v = val.trim().trim_matches('"');
                match key.trim() {
                    "reserve_free_trucks" => {
                        if let Ok(n) = v.parse() {
                            cfg.reserve_free = n;
                        }
                    }
                    "dwell_steps" => {
                        if let Ok(n) = v.parse() {
                            cfg.dwell_steps = n;
                        }
                    }
                    "add_threshold" => {
                        if let Ok(n) = v.parse() {
                            cfg.add_threshold = n;
                        }
                    }
                    "cooldown_evals" => {
                        if let Ok(n) = v.parse() {
                            cfg.cooldown_evals = n;
                        }
                    }
                    "max_recos_per_eval" => {
                        if let Ok(n) = v.parse() {
                            cfg.max_recos_per_eval = n;
                        }
                    }
                    "idle_threshold_steps" => {
                        if let Ok(n) = v.parse() {
                            cfg.idle_threshold_steps = n;
                        }
                    }
                    "min_idle_polls" => {
                        if let Ok(n) = v.parse() {
                            cfg.min_idle_polls = n;
                        }
                    }
                    "max_gap_steps" => {
                        if let Ok(n) = v.parse() {
                            cfg.max_gap_steps = n;
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    cfg
}

/// Load the `[fleet]` section via the shared config search order
/// (crate::config_candidates). Absent file/section = defaults.
pub fn load_fleet_config(db_path: &str) -> FleetConfig {
    for path in crate::config_candidates(db_path) {
        if let Ok(text) = std::fs::read_to_string(&path) {
            return parse_fleet_toml(&text);
        }
    }
    FleetConfig::default()
}

// ---------------------------------------------------------------------------
// Payload — CoiBridge 0.6.7 /coi/v1/fleet
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct ExcavatorRow {
    pub id: i64,
    pub proto: String,
    pub state: String,
    pub state_age_steps: i64,
    pub is_idle: bool,
    pub is_full: bool,
    pub cargo_qty: i64,
    pub cargo_product: Option<String>,
    pub bucket_capacity: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TowerRow {
    pub id: i64,
    pub proto: String,
    pub pos: [i64; 3],
    pub zone_mask: String,
    pub bbox_min: [i64; 2],
    pub bbox_max: [i64; 2],
    pub area_vertices: Vec<[i64; 2]>,
    pub excavators_total: i64,
    pub trucks_total: i64,
    pub allow_non_assigned_output: bool,
    pub assigned_outputs: Vec<i64>,
    pub assigned_inputs: Vec<i64>,
    pub excavators: Vec<ExcavatorRow>,
}

/// The vehicle's current job (CoiBridge 0.6.8+, recon round
/// 18 — every member is a public game property: the job id, the
/// concrete class name, the game's own JobInfo sentence, and
/// for cargo jobs the structured product + quantity).
#[derive(Debug, Clone, PartialEq)]
pub struct JobRow {
    pub id: i64,
    pub class: String,
    pub info: Option<String>,
    pub is_true: bool,
    pub cargo_product: Option<String>,
    pub cargo_qty: Option<i64>,
    pub target_tile: Option<[i64; 2]>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct VehicleRow {
    pub id: i64,
    pub proto: String,
    pub kind: String,
    pub pos: [i64; 2],
    pub assigned_to: Option<i64>,
    pub owner_kind: Option<String>,
    pub can_be_assigned: bool,
    pub has_true_job: bool,
    pub jobs_count: i64,
    pub needs_refueling: bool,
    pub is_fuel_tank_empty: bool,
    pub is_enabled: bool,
    pub is_paused: bool,
    pub is_spawned: bool,
    /// Trucks only (None for other kinds).
    pub capacity: Option<i64>,
    pub cargo_qty: i64,
    pub cargo_product: Option<String>,
    pub is_empty: bool,
    /// CoiBridge 0.6.8+; false on older payloads.
    pub is_moving: bool,
    /// Raw Fix64 lifetime-distance counter (unit deliberately
    /// not decoded); only its growth is used, as a movement
    /// corroboration. 0 when absent.
    pub lifetime_distance_raw: i64,
    /// CoiBridge 0.6.8+; None on older payloads.
    pub job: Option<JobRow>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OwnerRow {
    pub id: i64,
    pub proto: String,
    pub kind: String,
    pub vehicles_total: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FleetPayload {
    pub sim_step: i64,
    pub steps_per_second: i64,
    pub sim_paused: bool,
    pub towers: Vec<TowerRow>,
    pub vehicles: Vec<VehicleRow>,
    pub owners: Vec<OwnerRow>,
    pub free_by_proto: HashMap<String, i64>,
    pub vehicles_limit_left: i64,
    pub max_vehicles_limit: i64,
}

fn vi(v: &Value) -> i64 {
    v.as_i64().unwrap_or(0)
}

fn vs(v: &Value) -> String {
    v.as_str().unwrap_or("").to_string()
}

fn vb(v: &Value) -> bool {
    v.as_bool().unwrap_or(false)
}

fn pair(v: &Value) -> [i64; 2] {
    [vi(&v[0]), vi(&v[1])]
}

fn parse_excavator(v: &Value) -> ExcavatorRow {
    ExcavatorRow {
        id: vi(&v["id"]),
        proto: vs(&v["proto"]),
        state: vs(&v["state"]),
        state_age_steps: vi(&v["stateAgeSteps"]),
        is_idle: vb(&v["isIdle"]),
        is_full: vb(&v["isFull"]),
        cargo_qty: vi(&v["cargoQty"]),
        cargo_product: v["cargoProduct"].as_str().map(|s| s.to_string()),
        bucket_capacity: vi(&v["bucketCapacity"]),
    }
}

fn parse_job(v: &Value) -> Option<JobRow> {
    if !v.is_object() {
        return None;
    }
    let class = vs(&v["class"]);
    if class.is_empty() {
        return None;
    }
    let target = &v["targetTile"];
    Some(JobRow {
        id: vi(&v["id"]),
        class,
        info: v["info"].as_str().map(|s| s.to_string()),
        is_true: vb(&v["isTrue"]),
        cargo_product: v["cargoProduct"].as_str().map(|s| s.to_string()),
        cargo_qty: v["cargoQty"].as_i64(),
        target_tile: if target.is_array() {
            Some(pair(target))
        } else {
            None
        },
    })
}

/// Parse a fleet payload; None when the shape is not the 0.6.7
/// route's (absent route is handled by the caller as None fetch —
/// this guards against a payload that parses as JSON but is not
/// fleet data).
pub fn parse_payload(v: &Value) -> Option<FleetPayload> {
    if !v["towers"].is_array() || !v["vehicles"].is_array() {
        return None;
    }
    let mut towers = Vec::new();
    for t in v["towers"].as_array()? {
        let area = &t["area"];
        let mut vertices = Vec::new();
        if let Some(vs_arr) = area["vertices"].as_array() {
            for p in vs_arr {
                vertices.push(pair(p));
            }
        }
        let mut excavators = Vec::new();
        if let Some(exs) = t["excavators"].as_array() {
            for e in exs {
                excavators.push(parse_excavator(e));
            }
        }
        let ids = |k: &str| -> Vec<i64> {
            t[k].as_array()
                .map(|a| a.iter().map(vi).collect())
                .unwrap_or_default()
        };
        towers.push(TowerRow {
            id: vi(&t["id"]),
            proto: vs(&t["proto"]),
            pos: [vi(&t["pos"][0]), vi(&t["pos"][1]), vi(&t["pos"][2])],
            zone_mask: t["zoneMask"]
                .as_str()
                .map(|s| s.to_string())
                .unwrap_or_else(|| vi(&t["zoneMask"]).to_string()),
            bbox_min: pair(&area["bboxMin"]),
            bbox_max: pair(&area["bboxMax"]),
            area_vertices: vertices,
            excavators_total: vi(&t["excavatorsTotal"]),
            trucks_total: vi(&t["trucksTotal"]),
            allow_non_assigned_output: vb(&t["allowNonAssignedOutput"]),
            assigned_outputs: ids("assignedOutputs"),
            assigned_inputs: ids("assignedInputs"),
            excavators,
        });
    }
    let mut vehicles = Vec::new();
    for veh in v["vehicles"].as_array()? {
        vehicles.push(VehicleRow {
            id: vi(&veh["id"]),
            proto: vs(&veh["proto"]),
            kind: vs(&veh["kind"]),
            pos: pair(&veh["pos"]),
            assigned_to: veh["assignedTo"].as_i64(),
            owner_kind: veh["ownerKind"].as_str().map(|s| s.to_string()),
            can_be_assigned: vb(&veh["canBeAssigned"]),
            has_true_job: vb(&veh["hasTrueJob"]),
            jobs_count: vi(&veh["jobsCount"]),
            needs_refueling: vb(&veh["needsRefueling"]),
            is_fuel_tank_empty: vb(&veh["isFuelTankEmpty"]),
            is_enabled: vb(&veh["isEnabled"]),
            is_paused: vb(&veh["isPaused"]),
            is_spawned: vb(&veh["isSpawned"]),
            capacity: veh["capacity"].as_i64(),
            cargo_qty: vi(&veh["cargoQty"]),
            cargo_product: veh["cargoProduct"].as_str().map(|s| s.to_string()),
            is_empty: vb(&veh["isEmpty"]),
            is_moving: vb(&veh["isMoving"]),
            lifetime_distance_raw: vi(&veh["lifetimeDistanceRaw"]),
            job: parse_job(&veh["job"]),
        });
    }
    let mut owners = Vec::new();
    if let Some(arr) = v["owners"].as_array() {
        for o in arr {
            owners.push(OwnerRow {
                id: vi(&o["id"]),
                proto: vs(&o["proto"]),
                kind: vs(&o["kind"]),
                vehicles_total: vi(&o["vehiclesTotal"]),
            });
        }
    }
    let mut free_by_proto = HashMap::new();
    if let Some(obj) = v["pool"]["freeByProto"].as_object() {
        for (k, val) in obj {
            free_by_proto.insert(k.clone(), vi(val));
        }
    }
    Some(FleetPayload {
        sim_step: vi(&v["simStep"]),
        steps_per_second: v["stepsPerSecond"].as_i64().unwrap_or(10).max(1),
        sim_paused: vb(&v["simPaused"]),
        towers,
        vehicles,
        owners,
        free_by_proto,
        vehicles_limit_left: vi(&v["pool"]["vehiclesLimitLeft"]),
        max_vehicles_limit: vi(&v["pool"]["maxVehiclesLimit"]),
    })
}

// ---------------------------------------------------------------------------
// Joins — storages (sink headroom) + designations/deposits (remaining work)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct WorkRect {
    /// [minX, minY, maxXExcl, maxYExcl)
    pub rect: [i64; 4],
    pub fulfilled: bool,
    /// Deposit quantity for deposit regions; None for designations.
    pub quantity: Option<i64>,
}

#[derive(Debug, Clone, Default)]
pub struct Joins {
    /// storage id -> (quantity, capacity). Empty when the
    /// storages payload was absent.
    pub storage_fill: HashMap<i64, (i64, i64)>,
    pub storages_present: bool,
    /// Mining designations (all fulfilment states) as rects.
    pub mining_rects: Vec<WorkRect>,
    /// Deposit regions as rects with remaining quantities.
    pub deposit_rects: Vec<WorkRect>,
    pub work_present: bool,
}

pub fn build_joins(
    storages: Option<&Value>,
    designations: Option<&Value>,
    deposits: Option<&Value>,
) -> Joins {
    let mut j = Joins::default();
    if let Some(s) = storages {
        j.storages_present = true;
        if let Some(rows) = s["storages"].as_array() {
            for r in rows {
                j.storage_fill
                    .insert(vi(&r["id"]), (vi(&r["quantity"]), vi(&r["capacity"])));
            }
        }
    }
    if let (Some(d), Some(dep)) = (designations, deposits) {
        j.work_present = true;
        if let Some(rows) = d["designations"].as_array() {
            for r in rows {
                if vs(&r["kind"]) != "mining" {
                    continue;
                }
                let a = &r["area"];
                j.mining_rects.push(WorkRect {
                    rect: [
                        vi(&a["minX"]),
                        vi(&a["minY"]),
                        vi(&a["maxXExcl"]),
                        vi(&a["maxYExcl"]),
                    ],
                    fulfilled: vb(&r["isFulfilled"]),
                    quantity: None,
                });
            }
        }
        if let Some(rows) = dep["deposits"].as_array() {
            for r in rows {
                j.deposit_rects.push(WorkRect {
                    rect: [
                        vi(&r["minX"]),
                        vi(&r["minY"]),
                        vi(&r["maxX"]) + 1,
                        vi(&r["maxY"]) + 1,
                    ],
                    fulfilled: false,
                    quantity: Some(vi(&r["quantity"])),
                });
            }
        }
    }
    j
}

fn rects_intersect(a: [i64; 4], b: [i64; 4]) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}

// ---------------------------------------------------------------------------
// Session memory — poll history + suppression state
// ---------------------------------------------------------------------------

/// Companion-side session state for the dispatcher (design
/// §§3.4–3.5). Held by the web server; stage (a) never persists
/// it — a restart simply starts a fresh observation session.
#[derive(Debug, Default)]
pub struct FleetMemory {
    pub prev: Option<FleetPayload>,
    pub last: Option<FleetPayload>,
    pub last_poll_unix: u64,
    pub eval_count: u64,
    /// (tower id, proto, 'a' add / 'r' remove) -> evaluation at
    /// which that recommendation was last shown.
    pub last_reco: HashMap<(i64, String, char), u64>,
    /// Towers whose truck count rose between two stored polls.
    /// Stage (a) applies nothing, so any rise is a hand
    /// adjustment; removals from these towers are suspended for
    /// the session (design §3.5).
    pub hand_touched: HashSet<i64>,
    /// Stage A.5: per-vehicle activity tracks, updated on every
    /// advancing poll. Session-only, like the rest of this
    /// memory — a restart starts a fresh observation session
    /// and says so (durations are never reconstructed across
    /// an unobserved restart gap).
    pub activity: HashMap<i64, VehicleTrack>,
}

impl FleetMemory {
    pub fn new() -> Self {
        Self::default()
    }

    /// Advance the poll history with a fresh payload. Advances
    /// only when the sim step moved or 30 s of wall time passed
    /// since the stored poll — a page re-render at the same sim
    /// step must not manufacture a "second poll". Returns whether
    /// the history advanced.
    pub fn observe(&mut self, cur: FleetPayload, now_unix: u64) -> bool {
        let advance = match &self.last {
            None => true,
            Some(l) => {
                cur.sim_step != l.sim_step || now_unix.saturating_sub(self.last_poll_unix) >= 30
            }
        };
        if !advance {
            return false;
        }
        match self.last.take() {
            Some(old_last) => {
                for t in &cur.towers {
                    if let Some(before) = old_last.towers.iter().find(|x| x.id == t.id) {
                        if t.trucks_total > before.trucks_total {
                            self.hand_touched.insert(t.id);
                        }
                    }
                }
                self.track_interval(&old_last, &cur);
                self.prev = Some(old_last);
            }
            None => {
                for v in &cur.vehicles {
                    self.activity
                        .insert(v.id, VehicleTrack::first(v, cur.sim_step));
                }
            }
        }
        self.last = Some(cur);
        self.last_poll_unix = now_unix;
        self.eval_count += 1;
        true
    }

    /// Stage A.5: fold one poll interval (prev -> cur) into the
    /// per-vehicle activity tracks. All durations are sim steps
    /// between observations at known sim steps; an interval's
    /// step gap is recorded on any running idle spell so a long
    /// unobserved gap can never silently count as proven idle
    /// time (classify_activity checks it against the config).
    fn track_interval(&mut self, prevp: &FleetPayload, cur: &FleetPayload) {
        let gap = cur.sim_step - prevp.sim_step;
        for v in &cur.vehicles {
            let Some(pv) = prevp.vehicles.iter().find(|x| x.id == v.id) else {
                self.activity
                    .insert(v.id, VehicleTrack::first(v, cur.sim_step));
                continue;
            };
            let t = self
                .activity
                .entry(v.id)
                .or_insert_with(|| VehicleTrack::first(pv, prevp.sim_step));
            let p = t.prev.clone();
            let moved = v.pos != p.pos || v.is_moving || v.lifetime_distance_raw > p.distance_raw;
            let cargo_changed = v.cargo_qty != p.cargo_qty || v.cargo_product != p.cargo_product;
            let cur_job = effective_job(v);
            let cur_job_id = cur_job.map(|j| j.id);
            let step = cur.sim_step;
            let mut texts: Vec<String> = Vec::new();
            match (p.job_id, cur_job_id) {
                (None, Some(_)) => {
                    texts.push(format!("Job gained: {}", job_label(cur_job)));
                }
                (Some(_), None) => {
                    texts.push(format!(
                        "Job ended: {}",
                        p.job_class.as_deref().unwrap_or("job")
                    ));
                }
                (Some(a), Some(b)) if a != b => {
                    texts.push(format!(
                        "Job changed: {} → {}",
                        p.job_class.as_deref().unwrap_or("job"),
                        job_label(cur_job)
                    ));
                }
                _ => {}
            }
            if p.job_id.is_none() && cur_job_id.is_none() {
                // No job blocks on either side (CoiBridge older
                // than 0.6.8): fall back to the true-job flag.
                if !p.has_true_job && v.has_true_job {
                    texts.push("Job gained (detail needs CoiBridge 0.6.8+)".to_string());
                } else if p.has_true_job && !v.has_true_job {
                    texts.push("Job ended (detail needs CoiBridge 0.6.8+)".to_string());
                }
            }
            if cargo_changed {
                let prod = |q: i64, pr: &Option<String>| -> String {
                    match pr {
                        Some(name) => format!("{q} × {name}"),
                        None => format!("{q}"),
                    }
                };
                if p.cargo_qty == 0 && v.cargo_qty > 0 {
                    texts.push(format!(
                        "Cargo loaded: {}",
                        prod(v.cargo_qty, &v.cargo_product)
                    ));
                } else if p.cargo_qty > 0 && v.cargo_qty == 0 {
                    texts.push(format!(
                        "Cargo emptied (was {})",
                        prod(p.cargo_qty, &p.cargo_product)
                    ));
                } else {
                    texts.push(format!(
                        "Cargo changed: {} → {}",
                        prod(p.cargo_qty, &p.cargo_product),
                        prod(v.cargo_qty, &v.cargo_product)
                    ));
                }
            }
            if p.assigned_to != v.assigned_to {
                texts.push(format!(
                    "Assignment changed: {} → {}",
                    owner_label_parts(p.assigned_to, &p.owner_kind),
                    owner_label(v)
                ));
            }
            if moved && !t.moved_last_interval {
                texts.push("Movement started".to_string());
            } else if !moved && t.moved_last_interval {
                texts.push("Movement stopped".to_string());
            }
            if !p.needs_refueling && v.needs_refueling {
                texts.push("Refuel needed".to_string());
            } else if p.needs_refueling && !v.needs_refueling {
                texts.push("Refuel flag cleared".to_string());
            }
            if !p.fuel_empty && v.is_fuel_tank_empty {
                texts.push("Fuel tank empty".to_string());
            } else if p.fuel_empty && !v.is_fuel_tank_empty {
                texts.push("Fuel tank no longer empty".to_string());
            }
            for text in texts {
                t.events.push(VehicleEvent { step, text });
            }
            if t.events.len() > MAX_VEHICLE_EVENTS {
                let drop = t.events.len() - MAX_VEHICLE_EVENTS;
                t.events.drain(..drop);
            }
            let active = v.has_true_job || moved || cargo_changed;
            if active {
                t.inactive_since = None;
                t.spell_max_gap_steps = 0;
            } else {
                if t.inactive_since.is_none() {
                    t.inactive_since = Some(prevp.sim_step);
                }
                t.spell_max_gap_steps = t.spell_max_gap_steps.max(gap);
            }
            if moved {
                t.last_moved_step = Some(step);
            }
            if v.has_true_job {
                t.last_job_step = Some(step);
            }
            if cargo_changed {
                t.last_cargo_change_step = Some(step);
            }
            t.observations += 1;
            t.last_step = step;
            t.moved_last_interval = moved;
            t.prev = PrevVeh::of(v);
        }
    }
}

// ---------------------------------------------------------------------------
// Stage A.5 — per-vehicle activity tracking + classification
// ---------------------------------------------------------------------------

pub const MAX_VEHICLE_EVENTS: usize = 24;

/// One observed transition in a vehicle's recent history.
#[derive(Debug, Clone, PartialEq)]
pub struct VehicleEvent {
    pub step: i64,
    pub text: String,
}

/// The previous observation's facts for one vehicle (the
/// transition-detection baseline inside a track).
#[derive(Debug, Clone)]
struct PrevVeh {
    pos: [i64; 2],
    has_true_job: bool,
    job_id: Option<i64>,
    job_class: Option<String>,
    cargo_qty: i64,
    cargo_product: Option<String>,
    assigned_to: Option<i64>,
    owner_kind: Option<String>,
    needs_refueling: bool,
    fuel_empty: bool,
    distance_raw: i64,
}

impl PrevVeh {
    fn of(v: &VehicleRow) -> Self {
        let job = effective_job(v);
        PrevVeh {
            pos: v.pos,
            has_true_job: v.has_true_job,
            job_id: job.map(|j| j.id),
            job_class: job.map(|j| j.class.clone()),
            cargo_qty: v.cargo_qty,
            cargo_product: v.cargo_product.clone(),
            assigned_to: v.assigned_to,
            owner_kind: v.owner_kind.clone(),
            needs_refueling: v.needs_refueling,
            fuel_empty: v.is_fuel_tank_empty,
            distance_raw: v.lifetime_distance_raw,
        }
    }
}

/// Per-vehicle session track. Every duration is in sim steps
/// between observations; nothing here survives a restart and
/// nothing pretends to span an unobserved gap.
#[derive(Debug, Clone)]
pub struct VehicleTrack {
    pub observations: u64,
    pub first_step: i64,
    pub last_step: i64,
    /// Start step of the current no-activity spell (no true
    /// job, no movement, no cargo change), if one is running.
    pub inactive_since: Option<i64>,
    /// Largest poll gap (sim steps) seen inside the current
    /// spell — classify_activity refuses to call a spell proven
    /// when this exceeds the configured maximum.
    pub spell_max_gap_steps: i64,
    pub last_moved_step: Option<i64>,
    pub last_job_step: Option<i64>,
    pub last_cargo_change_step: Option<i64>,
    pub moved_last_interval: bool,
    pub events: Vec<VehicleEvent>,
    prev: PrevVeh,
}

impl VehicleTrack {
    fn first(v: &VehicleRow, step: i64) -> Self {
        VehicleTrack {
            observations: 1,
            first_step: step,
            last_step: step,
            inactive_since: if !v.has_true_job && !v.is_moving {
                Some(step)
            } else {
                None
            },
            spell_max_gap_steps: 0,
            last_moved_step: if v.is_moving { Some(step) } else { None },
            last_job_step: if v.has_true_job { Some(step) } else { None },
            last_cargo_change_step: None,
            moved_last_interval: v.is_moving,
            events: Vec::new(),
            prev: PrevVeh::of(v),
        }
    }
}

/// The job that counts for activity purposes: a served job
/// block only counts when the game marks it a true job
/// (navigation legs and the empty job do not).
fn effective_job(v: &VehicleRow) -> Option<&JobRow> {
    v.job.as_ref().filter(|j| j.is_true)
}

fn job_label(job: Option<&JobRow>) -> String {
    match job {
        Some(j) => match &j.info {
            Some(info) => format!("{} — {}", j.class, info),
            None => j.class.clone(),
        },
        None => "job".to_string(),
    }
}

pub fn owner_label(v: &VehicleRow) -> String {
    owner_label_parts(v.assigned_to, &v.owner_kind)
}

fn owner_label_parts(assigned_to: Option<i64>, owner_kind: &Option<String>) -> String {
    match assigned_to {
        None => "free pool".to_string(),
        Some(id) => match owner_kind {
            Some(k) => format!("#{id} ({k})"),
            None => format!("#{id}"),
        },
    }
}

pub fn fmt_steps(steps: i64, steps_per_sec: i64) -> String {
    format!(
        "{} steps ({} game-sec)",
        steps,
        steps / steps_per_sec.max(1)
    )
}

/// One vehicle's inferred activity at render time.
#[derive(Debug, Clone, PartialEq)]
pub struct VehicleActivity {
    /// Stable slug for filtering: working-moving,
    /// job-stationary, idle-assigned, idle-free, loaded-idle,
    /// refuel, disabled, vehicle-paused, unspawned,
    /// excavator-state, no-job, insufficient.
    pub slug: &'static str,
    pub label: String,
    pub evidence: Vec<String>,
    /// Proven idle duration when (and only when) an idle class
    /// is asserted.
    pub idle_for_steps: Option<i64>,
}

/// Classify one vehicle. Evidence-labelled and deliberately
/// conservative: loading / unloading / waiting / stuck are NOT
/// distinguished (the payloads do not prove which), and an idle
/// conviction needs the configured step threshold, the
/// configured minimum observation count, and no over-long
/// unobserved gap inside the spell.
pub fn classify_activity(
    v: &VehicleRow,
    ex: Option<&ExcavatorRow>,
    track: Option<&VehicleTrack>,
    step_now: i64,
    steps_per_sec: i64,
    cfg: &FleetConfig,
) -> VehicleActivity {
    let mk = |slug: &'static str, label: String, evidence: Vec<String>| VehicleActivity {
        slug,
        label,
        evidence,
        idle_for_steps: None,
    };
    if !v.is_spawned {
        return mk(
            "unspawned",
            "Not spawned".to_string(),
            vec!["the vehicle is not spawned — excluded from idle judgement".to_string()],
        );
    }
    if v.is_paused {
        return mk(
            "vehicle-paused",
            "Vehicle paused".to_string(),
            vec!["the vehicle itself is paused in-game — excluded from idle judgement".to_string()],
        );
    }
    if !v.is_enabled {
        return mk(
            "disabled",
            "Disabled".to_string(),
            vec!["the vehicle is disabled in-game — excluded from idle judgement".to_string()],
        );
    }
    if v.kind == "excavator" {
        if let Some(e) = ex {
            return mk(
                "excavator-state",
                format!("Excavator: {}", e.state),
                vec![
                    format!(
                        "in this state for {} (the game's own excavator state, no inference)",
                        fmt_steps(e.state_age_steps, steps_per_sec)
                    ),
                    format!("bucket cargo {} of {}", e.cargo_qty, e.bucket_capacity),
                ],
            );
        }
    }
    if v.needs_refueling || v.is_fuel_tank_empty {
        let mut ev = Vec::new();
        if v.is_fuel_tank_empty {
            ev.push("fuel tank is empty (game flag)".to_string());
        }
        if v.needs_refueling {
            ev.push("needs refuelling (game flag)".to_string());
        }
        if let Some(j) = &v.job {
            ev.push(format!("current job: {}", job_label(Some(j))));
        }
        return mk("refuel", "Needs refuelling".to_string(), ev);
    }
    if v.has_true_job {
        let moved = v.is_moving || track.map(|t| t.moved_last_interval).unwrap_or(false);
        let mut ev = vec![format!(
            "current job: {}",
            job_label(effective_job(v).or(v.job.as_ref()))
        )];
        if let Some(t) = track {
            ev.push(format!("tracked over {} poll(s)", t.observations));
        }
        if moved {
            ev.push(
                "movement observed (tile position changed, IsMoving, or the lifetime distance counter grew)"
                    .to_string(),
            );
            return mk("working-moving", "Working — moving".to_string(), ev);
        }
        ev.push(
            "no movement observed — loading, unloading, waiting and stuck are not distinguishable from the fleet payload"
                .to_string(),
        );
        if let Some(t) = track {
            if let Some(s) = t.last_moved_step {
                ev.push(format!(
                    "last movement at step {} ({} ago)",
                    s,
                    fmt_steps(step_now - s, steps_per_sec)
                ));
            }
        }
        return mk("job-stationary", "Has job — not moving".to_string(), ev);
    }
    // No true job: the idle family, or an honest "not proven".
    let Some(t) = track else {
        return mk(
            "insufficient",
            "No job — not yet tracked".to_string(),
            vec!["first observation — a single poll never convicts".to_string()],
        );
    };
    let Some(since) = t.inactive_since else {
        let mut ev = vec![
            "no true job now, but it moved, changed cargo, or held a job within the last poll interval"
                .to_string(),
        ];
        if let Some(s) = t.last_job_step {
            ev.push(format!(
                "last held a job at step {} ({} ago)",
                s,
                fmt_steps(step_now - s, steps_per_sec)
            ));
        }
        return mk("no-job", "No job — recently active".to_string(), ev);
    };
    let idle_for = step_now - since;
    if t.observations < cfg.min_idle_polls {
        return mk(
            "insufficient",
            "No job — watching".to_string(),
            vec![format!(
                "inactive for {} across {} poll(s) — idle needs at least {} polls",
                fmt_steps(idle_for, steps_per_sec),
                t.observations,
                cfg.min_idle_polls
            )],
        );
    }
    if t.spell_max_gap_steps > cfg.max_gap_steps {
        return mk(
            "insufficient",
            "No job — spell unproven".to_string(),
            vec![format!(
                "the longest unobserved gap inside this spell is {} — over the {} limit, so continuity is unproven",
                fmt_steps(t.spell_max_gap_steps, steps_per_sec),
                fmt_steps(cfg.max_gap_steps, steps_per_sec)
            )],
        );
    }
    if idle_for < cfg.idle_threshold_steps {
        return mk(
            "insufficient",
            "No job — watching".to_string(),
            vec![format!(
                "no job, movement or cargo change for {} across {} polls — below the {} idle threshold",
                fmt_steps(idle_for, steps_per_sec),
                t.observations,
                fmt_steps(cfg.idle_threshold_steps, steps_per_sec)
            )],
        );
    }
    let mut ev = vec![
        format!(
            "no true job, no tile movement and no cargo change since step {} — {} across {} polls",
            since,
            fmt_steps(idle_for, steps_per_sec),
            t.observations
        ),
        "movement is tile displacement between polls, not road distance".to_string(),
    ];
    if let Some(s) = t.last_moved_step {
        ev.push(format!("last movement at step {}", s));
    }
    let (slug, label) = if v.cargo_qty > 0 {
        ("loaded-idle", "Loaded and idle")
    } else if v.assigned_to.is_some() {
        ("idle-assigned", "Idle — assigned")
    } else {
        ("idle-free", "Idle — free pool")
    };
    let mut act = mk(slug, label.to_string(), ev);
    act.idle_for_steps = Some(idle_for);
    act
}

// ---------------------------------------------------------------------------
// Evaluation
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub enum Verdict {
    Add { proto: String },
    Remove { proto: String },
    NoMove,
    ObserveOnly,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Sink {
    /// Assigned output storages are known and have free room.
    Known { free: i64, total: i64 },
    /// Assigned output storages are known and completely full.
    Full { total: i64 },
    /// No assigned outputs and the tower may not use others.
    Constrained,
    /// No assigned outputs, but the tower may deliver anywhere.
    Open,
    /// Headroom cannot be verified from the payloads at hand.
    Unknown,
}

#[derive(Debug, Clone)]
pub struct TowerAssessment {
    pub tower_id: i64,
    pub verdict: Verdict,
    pub starvation_score: f64,
    pub sink: Sink,
    /// Attributed remaining work — a GEOMETRIC estimate (deposit
    /// regions intersecting the tower's area bounding box), None
    /// when attribution is unknown. Unknown is never zero.
    pub remaining: Option<i64>,
    pub evidence: Vec<String>,
    pub suppressed: Vec<String>,
}

#[derive(Debug)]
pub struct FleetEvaluation {
    pub assessments: Vec<TowerAssessment>,
    /// Recommendation keys actually emitted, for the caller to
    /// record into FleetMemory::last_reco.
    pub reco_keys: Vec<(i64, String, char)>,
}

/// Per-tower working state, computed before the global
/// supply-allocation pass.
struct TowerWork {
    idx: usize,
    starvation_score: f64,
    starving_lines: Vec<String>,
    surplus_by_proto: Vec<(String, i64)>,
    surplus_lines: Vec<String>,
    sink: Sink,
    remaining: Option<i64>,
    veto: Option<String>,
    add_indicated: bool,
}

fn sink_for(tower: &TowerRow, joins: &Joins) -> Sink {
    if tower.assigned_outputs.is_empty() {
        if tower.allow_non_assigned_output {
            return Sink::Open;
        }
        return Sink::Constrained;
    }
    if !joins.storages_present {
        return Sink::Unknown;
    }
    let mut free = 0i64;
    let mut total = 0i64;
    let mut known = 0usize;
    for id in &tower.assigned_outputs {
        if let Some((qty, cap)) = joins.storage_fill.get(id) {
            free += (cap - qty).max(0);
            total += cap;
            known += 1;
        }
    }
    if known == 0 {
        // None of the assigned outputs are storages (they may be
        // sorters or towers) — headroom is unverifiable here.
        return Sink::Unknown;
    }
    if free <= 0 {
        Sink::Full { total }
    } else {
        Sink::Known { free, total }
    }
}

/// Remaining-work attribution (design §1.3/§5): a work item that
/// intersects exactly one tower's area bbox is attributed to it;
/// an item intersecting two or more is contested and attributed
/// to none — and any tower touching a contested item has unknown
/// remaining work, never zero.
fn attribute_remaining(towers: &[TowerRow], joins: &Joins) -> Vec<Option<i64>> {
    let mut out = Vec::with_capacity(towers.len());
    if !joins.work_present {
        for _ in towers {
            out.push(None);
        }
        return out;
    }
    let tower_rect = |t: &TowerRow| -> [i64; 4] {
        [
            t.bbox_min[0],
            t.bbox_min[1],
            t.bbox_max[0] + 1,
            t.bbox_max[1] + 1,
        ]
    };
    for t in towers {
        let tr = tower_rect(t);
        let mut contested = false;
        let mut dep_qty = 0i64;
        let mut dep_n = 0usize;
        let mut desig_n = 0usize;
        let mut desig_open = 0usize;
        let hits = |rect: [i64; 4]| -> usize {
            towers
                .iter()
                .filter(|x| rects_intersect(tower_rect(x), rect))
                .count()
        };
        for d in &joins.deposit_rects {
            if rects_intersect(tr, d.rect) {
                if hits(d.rect) >= 2 {
                    contested = true;
                } else {
                    dep_n += 1;
                    dep_qty += d.quantity.unwrap_or(0);
                }
            }
        }
        for d in &joins.mining_rects {
            if rects_intersect(tr, d.rect) {
                if hits(d.rect) >= 2 {
                    contested = true;
                } else {
                    desig_n += 1;
                    if !d.fulfilled {
                        desig_open += 1;
                    }
                }
            }
        }
        if contested {
            out.push(None);
        } else if dep_n > 0 {
            out.push(Some(dep_qty));
        } else if desig_n > 0 && desig_open == 0 {
            // Every attributed mining designation is fulfilled
            // and no deposit region remains: positively worked
            // out — the ONLY zero this function returns without
            // an attributed deposit sum behind it.
            out.push(Some(0));
        } else {
            // Unfulfilled designations (present, unquantified) or
            // nothing attributed at all: unknown, never zero.
            out.push(None);
        }
    }
    out
}

/// The Stage A evaluation. Pure: all session state arrives as
/// arguments and emitted recommendations leave as `reco_keys`
/// for the caller to record.
pub fn evaluate(
    cur: &FleetPayload,
    prev: Option<&FleetPayload>,
    joins: &Joins,
    cfg: &FleetConfig,
    mem: &FleetMemory,
) -> FleetEvaluation {
    let steps_per_sec = cur.steps_per_second.max(1);
    // Two polls only count as two polls when the sim advanced
    // between them (fail-closed, design §3.6).
    let two_polls = match prev {
        Some(p) => cur.sim_step > p.sim_step,
        None => false,
    };
    let remaining = attribute_remaining(&cur.towers, joins);

    // ---- pass 1: per-tower signals ----
    let mut works: Vec<TowerWork> = Vec::with_capacity(cur.towers.len());
    for (idx, t) in cur.towers.iter().enumerate() {
        let sink = sink_for(t, joins);
        let rem = remaining[idx];
        let mut score = 0.0f64;
        let mut starving_lines = Vec::new();
        let prev_tower = prev.and_then(|p| p.towers.iter().find(|x| x.id == t.id));
        for ex in &t.excavators {
            if ex.state != "WaitingForTruck" {
                continue;
            }
            let dwell_ok = ex.state_age_steps >= cfg.dwell_steps;
            let seen_twice = two_polls
                && prev_tower
                    .map(|pt| {
                        pt.excavators
                            .iter()
                            .any(|pe| pe.id == ex.id && pe.state == "WaitingForTruck")
                    })
                    .unwrap_or(false);
            if dwell_ok || seen_twice {
                let w = ex.bucket_capacity.max(1) as f64 / 20.0;
                score += w;
                starving_lines.push(format!(
                    "{} #{} has been WaitingForTruck for {} game-seconds ({} steps) — bucket {}, weight {:.1}.",
                    ex.proto,
                    ex.id,
                    ex.state_age_steps / steps_per_sec,
                    ex.state_age_steps,
                    ex.bucket_capacity,
                    w
                ));
            } else {
                starving_lines.push(format!(
                    "{} #{} is WaitingForTruck but only for {} steps (dwell threshold {} and not yet seen in two polls) — noted, not scored.",
                    ex.proto,
                    ex.id,
                    ex.state_age_steps,
                    cfg.dwell_steps
                ));
            }
        }
        // Surplus: trucks idle with no true job in BOTH polls.
        // Refuelling trucks are excluded (design §5: a refuelling
        // truck is not idle surplus). New arrivals are counted
        // separately — minimum dwell suppresses their removal.
        let mut surplus_map: HashMap<String, i64> = HashMap::new();
        let mut surplus_lines = Vec::new();
        if two_polls {
            if let Some(p) = prev {
                for v in cur
                    .vehicles
                    .iter()
                    .filter(|v| v.kind == "truck" && v.assigned_to == Some(t.id))
                {
                    let idle_now =
                        !v.has_true_job && v.is_enabled && v.is_spawned && !v.needs_refueling;
                    if !idle_now {
                        continue;
                    }
                    let before = p.vehicles.iter().find(|pv| pv.id == v.id);
                    let was_idle_same_tower = before
                        .map(|pv| {
                            pv.assigned_to == Some(t.id)
                                && !pv.has_true_job
                                && pv.is_enabled
                                && !pv.needs_refueling
                        })
                        .unwrap_or(false);
                    if was_idle_same_tower {
                        *surplus_map.entry(v.proto.clone()).or_insert(0) += 1;
                    }
                }
            }
            for (proto, n) in &surplus_map {
                surplus_lines.push(format!(
                    "{n} {proto} assigned here has had no true job across the last two polls (and is not refuelling) — surplus evidence."
                ));
            }
        }
        let mut surplus_by_proto: Vec<(String, i64)> = surplus_map.into_iter().collect();
        surplus_by_proto.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));

        // Vetoes on an ADD (design §3.1/§3.4): full sink, unknown
        // or constrained sink headroom, zero remaining work.
        let mut veto: Option<String> = None;
        match &sink {
            Sink::Full { .. } => veto = Some("sink is full".to_string()),
            Sink::Constrained => {
                veto = Some("sink headroom unknown (no assigned outputs)".to_string())
            }
            Sink::Unknown => veto = Some("sink headroom unverifiable".to_string()),
            _ => {}
        }
        if rem == Some(0) {
            veto = Some("no remaining work attributed to this tower".to_string());
        }
        works.push(TowerWork {
            idx,
            starvation_score: score,
            starving_lines,
            surplus_by_proto,
            surplus_lines,
            sink,
            remaining: rem,
            veto,
            add_indicated: score >= cfg.add_threshold,
        });
    }

    // ---- pass 2: verdicts, with the global supply walk ----
    // Free supply above the reserve, per proto.
    let mut supply: HashMap<String, i64> = HashMap::new();
    for (proto, n) in &cur.free_by_proto {
        supply.insert(proto.clone(), (*n - cfg.reserve_free).max(0));
    }
    let mut reco_budget = cfg.max_recos_per_eval;
    let mut reco_keys: Vec<(i64, String, char)> = Vec::new();
    let mut verdicts: Vec<(Verdict, Vec<String>)> = cur
        .towers
        .iter()
        .map(|_| (Verdict::NoMove, Vec::new()))
        .collect();

    let in_cooldown = |mem: &FleetMemory, key: &(i64, String, char)| -> bool {
        match mem.last_reco.get(key) {
            Some(&at) => {
                let diff = mem.eval_count.saturating_sub(at);
                diff >= 1 && diff <= cfg.cooldown_evals
            }
            None => false,
        }
    };

    if cur.sim_paused {
        for v in verdicts.iter_mut() {
            v.0 = Verdict::ObserveOnly;
            v.1.push(
                "The game is paused — sensing only, no recommendation is actionable.".to_string(),
            );
        }
    } else {
        // ADDs first, strongest claim first (design §3.2 global
        // competition check), each consuming one unit of supply.
        let mut order: Vec<usize> = (0..works.len()).collect();
        order.sort_by(|&a, &b| {
            works[b]
                .starvation_score
                .partial_cmp(&works[a].starvation_score)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(cur.towers[a].id.cmp(&cur.towers[b].id))
        });
        for &wi in &order {
            let w = &works[wi];
            let t = &cur.towers[w.idx];
            if !w.add_indicated {
                continue;
            }
            let mut suppressed: Vec<String> = Vec::new();
            if let Some(veto) = &w.veto {
                suppressed.push(format!(
                    "Add suppressed: {veto} — starvation alone does not move trucks into a dead end."
                ));
                verdicts[w.idx].1.extend(suppressed);
                continue;
            }
            // Proto choice: prefer a proto already working at
            // this tower that the pool can supply; else the proto
            // with the most usable supply (tie: larger capacity).
            let assigned_protos: Vec<String> = {
                let mut seen: Vec<String> = Vec::new();
                for v in cur
                    .vehicles
                    .iter()
                    .filter(|v| v.kind == "truck" && v.assigned_to == Some(t.id))
                {
                    if !seen.contains(&v.proto) {
                        seen.push(v.proto.clone());
                    }
                }
                seen
            };
            let cap_of = |proto: &str| -> i64 {
                cur.vehicles
                    .iter()
                    .filter(|v| v.proto == proto && v.capacity.is_some())
                    .filter_map(|v| v.capacity)
                    .max()
                    .unwrap_or(0)
            };
            let mut candidates: Vec<String> = supply
                .iter()
                .filter(|(_, n)| **n > 0)
                .map(|(p, _)| p.clone())
                .collect();
            candidates.sort_by(|a, b| {
                let at = assigned_protos.contains(a);
                let bt = assigned_protos.contains(b);
                bt.cmp(&at)
                    .then(supply[b].cmp(&supply[a]))
                    .then(cap_of(b).cmp(&cap_of(a)))
                    .then(a.cmp(b))
            });
            let Some(proto) = candidates.into_iter().next() else {
                suppressed.push(format!(
                    "Add suppressed: the free pool is at or below the reserve ({} per proto) for every truck type — general logistics keeps its trucks.",
                    cfg.reserve_free
                ));
                verdicts[w.idx].1.extend(suppressed);
                continue;
            };
            let key = (t.id, proto.clone(), 'a');
            if in_cooldown(mem, &key) {
                suppressed.push(format!(
                    "Add of one {proto} was already recommended within the cooldown window ({} evaluations) — not repeated.",
                    cfg.cooldown_evals
                ));
                verdicts[w.idx].1.extend(suppressed);
                continue;
            }
            if reco_budget == 0 {
                suppressed.push(
                    "Add suppressed: this evaluation's recommendation ceiling is spent — strongest claims first.".to_string(),
                );
                verdicts[w.idx].1.extend(suppressed);
                continue;
            }
            *supply.get_mut(&proto).unwrap() -= 1;
            reco_budget -= 1;
            reco_keys.push(key);
            verdicts[w.idx].0 = Verdict::Add { proto };
        }
        // REMOVEs: only where nothing is starving (hysteresis —
        // starvation score exactly 0) and surplus is sustained.
        for &wi in &order {
            let w = &works[wi];
            let t = &cur.towers[w.idx];
            if verdicts[w.idx].0 != Verdict::NoMove {
                continue;
            }
            if w.starvation_score > 0.0 || w.surplus_by_proto.is_empty() {
                continue;
            }
            let (proto, _n) = w.surplus_by_proto[0].clone();
            let mut suppressed: Vec<String> = Vec::new();
            if mem.hand_touched.contains(&t.id) {
                suppressed.push(
                    "Removal suppressed: this tower's truck count rose outside Superintendent — it is treated as hand-managed for the rest of the session (adds are still allowed).".to_string(),
                );
            }
            // Minimum dwell: a truck of this proto arrived at
            // this tower since the previous poll.
            if let Some(p) = prev {
                if two_polls {
                    let arrived = cur.vehicles.iter().any(|v| {
                        v.kind == "truck"
                            && v.proto == proto
                            && v.assigned_to == Some(t.id)
                            && p.vehicles
                                .iter()
                                .find(|pv| pv.id == v.id)
                                .map(|pv| pv.assigned_to != Some(t.id))
                                .unwrap_or(true)
                    });
                    if arrived {
                        suppressed.push(format!(
                            "Removal suppressed: a {proto} only arrived at this tower since the last poll — minimum dwell."
                        ));
                    }
                }
            }
            let key = (t.id, proto.clone(), 'r');
            if suppressed.is_empty() && in_cooldown(mem, &key) {
                suppressed.push(format!(
                    "Removal of one {proto} was already recommended within the cooldown window ({} evaluations) — not repeated.",
                    cfg.cooldown_evals
                ));
            }
            if suppressed.is_empty() && reco_budget == 0 {
                suppressed.push(
                    "Removal suppressed: this evaluation's recommendation ceiling is spent."
                        .to_string(),
                );
            }
            if suppressed.is_empty() {
                reco_budget = reco_budget.saturating_sub(1);
                reco_keys.push(key);
                verdicts[w.idx].0 = Verdict::Remove { proto };
            } else {
                verdicts[w.idx].1.extend(suppressed);
            }
        }
    }

    // ---- assemble assessments with their evidence ----
    let mut assessments = Vec::with_capacity(cur.towers.len());
    for w in works {
        let t = &cur.towers[w.idx];
        let (verdict, extra_suppressed) = verdicts[w.idx].clone();
        let mut evidence = Vec::new();
        evidence.extend(w.starving_lines.iter().cloned());
        if w.starvation_score > 0.0 {
            evidence.push(format!(
                "Starvation score {:.1} (add threshold {:.1}).",
                w.starvation_score, cfg.add_threshold
            ));
        } else if !t.excavators.is_empty() {
            evidence
                .push("No excavator is starving: none is dwelling in WaitingForTruck.".to_string());
        }
        evidence.extend(w.surplus_lines.iter().cloned());
        match &verdict {
            Verdict::Add { proto } => {
                let free = cur.free_by_proto.get(proto).copied().unwrap_or(0);
                evidence.push(format!(
                    "Free pool: {free} {proto} available, reserve {} — one can be spared.",
                    cfg.reserve_free
                ));
            }
            Verdict::Remove { proto } => {
                evidence.push(format!(
                    "Recommendation: release one {proto} back to the free pool (type+count only — the game chooses which vehicle, and its current jobs would be cancelled in stage (b))."
                ));
            }
            Verdict::NoMove => {
                if w.starvation_score > 0.0 && w.starvation_score < cfg.add_threshold {
                    evidence.push(format!(
                        "Starvation score {:.1} is inside the hysteresis dead band (below the {:.1} add threshold) — left alone.",
                        w.starvation_score, cfg.add_threshold
                    ));
                }
            }
            Verdict::ObserveOnly => {}
        }
        let suppressed = extra_suppressed;
        assessments.push(TowerAssessment {
            tower_id: t.id,
            verdict,
            starvation_score: w.starvation_score,
            sink: w.sink,
            remaining: w.remaining,
            evidence,
            suppressed,
        });
    }
    FleetEvaluation {
        assessments,
        reco_keys,
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn excavator(id: i64, state: &str, age: i64, bucket: i64) -> Value {
        json!({
            "id": id, "proto": "ExcavatorT2", "state": state,
            "stateChangedStep": 1000, "stateAgeSteps": age,
            "isIdle": state == "Idle", "isFull": false,
            "cargoQty": 0, "cargoProduct": null, "bucketCapacity": bucket
        })
    }

    fn tower(id: i64, exs: Vec<Value>, trucks: i64, outputs: Vec<i64>, allow: bool) -> Value {
        json!({
            "id": id, "proto": "MineTower", "pos": [10, 10, 5],
            "zoneMask": "1",
            "area": {"vertices": [[0,0],[40,0],[40,40],[0,40]],
                     "bboxMin": [0,0], "bboxMax": [40,40]},
            "excavatorsTotal": exs.len(), "trucksTotal": trucks,
            "allowNonAssignedOutput": allow,
            "assignedOutputs": outputs, "assignedInputs": [],
            "excavators": exs
        })
    }

    fn truck(id: i64, assigned: Option<i64>, has_job: bool, free: bool) -> Value {
        let mut v = json!({
            "id": id, "proto": "TruckT2", "kind": "truck", "pos": [5, 5],
            "assignedTo": assigned, "ownerKind": assigned.map(|_| "tower"),
            "canBeAssigned": free, "hasTrueJob": has_job, "jobsCount": 0,
            "needsRefueling": false, "isFuelTankEmpty": false,
            "isEnabled": true, "isPaused": false, "isSpawned": true,
            "cargoQty": 0, "cargoProduct": null, "capacity": 60, "isEmpty": true
        });
        if assigned.is_none() {
            v["ownerKind"] = Value::Null;
        }
        v
    }

    fn payload(
        step: i64,
        paused: bool,
        towers: Vec<Value>,
        vehicles: Vec<Value>,
        free: Value,
    ) -> FleetPayload {
        let v = json!({
            "simStep": step, "stepsPerSecond": 10, "simPaused": paused,
            "towers": towers, "vehicles": vehicles, "owners": [],
            "pool": {"freeByProto": free, "vehiclesLimitLeft": 9, "maxVehiclesLimit": 40}
        });
        parse_payload(&v).expect("fixture parses")
    }

    fn joins_with_sink(fill: (i64, i64)) -> Joins {
        let storages = json!({"storages": [
            {"id": 501, "proto": "StorageLooseT2", "product": "Product_IronOre",
             "quantity": fill.0, "capacity": fill.1}
        ]});
        build_joins(Some(&storages), None, None)
    }

    fn starving_cur() -> FleetPayload {
        payload(
            5000,
            false,
            vec![tower(
                11,
                vec![excavator(21, "WaitingForTruck", 3600, 20)],
                2,
                vec![501],
                false,
            )],
            vec![
                truck(31, Some(11), true, false),
                truck(32, Some(11), true, false),
                truck(41, None, false, true),
                truck(42, None, false, true),
                truck(43, None, false, true),
                truck(44, None, false, true),
            ],
            json!({"TruckT2": 4}),
        )
    }

    #[test]
    fn starving_tower_recommends_add_one() {
        let cur = starving_cur();
        let mem = FleetMemory::new();
        let ev = evaluate(
            &cur,
            None,
            &joins_with_sink((100, 1000)),
            &FleetConfig::default(),
            &mem,
        );
        assert_eq!(ev.assessments.len(), 1);
        let a = &ev.assessments[0];
        assert_eq!(
            a.verdict,
            Verdict::Add {
                proto: "TruckT2".to_string()
            }
        );
        assert!(a
            .evidence
            .iter()
            .any(|e| e.contains("WaitingForTruck") && e.contains("360 game-seconds")));
        assert_eq!(ev.reco_keys.len(), 1);
    }

    #[test]
    fn full_sink_vetoes_the_add() {
        let cur = starving_cur();
        let mem = FleetMemory::new();
        let ev = evaluate(
            &cur,
            None,
            &joins_with_sink((1000, 1000)),
            &FleetConfig::default(),
            &mem,
        );
        let a = &ev.assessments[0];
        assert_eq!(a.verdict, Verdict::NoMove);
        assert_eq!(a.sink, Sink::Full { total: 1000 });
        assert!(a.suppressed.iter().any(|s| s.contains("sink is full")));
    }

    #[test]
    fn absent_storages_fail_closed() {
        let cur = starving_cur();
        let mem = FleetMemory::new();
        let ev = evaluate(&cur, None, &Joins::default(), &FleetConfig::default(), &mem);
        assert_eq!(ev.assessments[0].verdict, Verdict::NoMove);
        assert_eq!(ev.assessments[0].sink, Sink::Unknown);
    }

    #[test]
    fn reserve_blocks_the_add() {
        // Only 2 free (== reserve): nothing may be recommended away.
        let mut cur = starving_cur();
        cur.free_by_proto.insert("TruckT2".to_string(), 2);
        let mem = FleetMemory::new();
        let ev = evaluate(
            &cur,
            None,
            &joins_with_sink((0, 1000)),
            &FleetConfig::default(),
            &mem,
        );
        assert_eq!(ev.assessments[0].verdict, Verdict::NoMove);
        assert!(ev.assessments[0]
            .suppressed
            .iter()
            .any(|s| s.contains("reserve")));
    }

    #[test]
    fn dead_band_is_left_alone() {
        // One small excavator (bucket 6) starving: score 0.3 < 1.0.
        let cur = payload(
            5000,
            false,
            vec![tower(
                11,
                vec![excavator(21, "WaitingForTruck", 3600, 6)],
                2,
                vec![501],
                false,
            )],
            vec![truck(41, None, false, true)],
            json!({"TruckT2": 5}),
        );
        let mem = FleetMemory::new();
        let ev = evaluate(
            &cur,
            None,
            &joins_with_sink((0, 1000)),
            &FleetConfig::default(),
            &mem,
        );
        let a = &ev.assessments[0];
        assert_eq!(a.verdict, Verdict::NoMove);
        assert!(a.evidence.iter().any(|e| e.contains("dead band")));
    }

    #[test]
    fn fresh_waiting_is_noted_not_scored() {
        // WaitingForTruck for 50 steps only, single poll: no score.
        let cur = payload(
            5000,
            false,
            vec![tower(
                11,
                vec![excavator(21, "WaitingForTruck", 50, 20)],
                2,
                vec![501],
                false,
            )],
            vec![truck(41, None, false, true)],
            json!({"TruckT2": 5}),
        );
        let mem = FleetMemory::new();
        let ev = evaluate(
            &cur,
            None,
            &joins_with_sink((0, 1000)),
            &FleetConfig::default(),
            &mem,
        );
        let a = &ev.assessments[0];
        assert_eq!(a.starvation_score, 0.0);
        assert_eq!(a.verdict, Verdict::NoMove);
    }

    fn surplus_pair() -> (FleetPayload, FleetPayload) {
        let mk = |step: i64| {
            payload(
                step,
                false,
                vec![tower(
                    11,
                    vec![excavator(21, "DoJob", 900, 20)],
                    3,
                    vec![501],
                    false,
                )],
                vec![
                    truck(31, Some(11), false, false),
                    truck(32, Some(11), true, false),
                    truck(33, Some(11), true, false),
                ],
                json!({"TruckT2": 5}),
            )
        };
        (mk(4000), mk(5000))
    }

    #[test]
    fn sustained_idle_recommends_remove() {
        let (prev, cur) = surplus_pair();
        let mem = FleetMemory::new();
        let ev = evaluate(
            &cur,
            Some(&prev),
            &joins_with_sink((0, 1000)),
            &FleetConfig::default(),
            &mem,
        );
        assert_eq!(
            ev.assessments[0].verdict,
            Verdict::Remove {
                proto: "TruckT2".to_string()
            }
        );
    }

    #[test]
    fn single_poll_never_removes() {
        let (_prev, cur) = surplus_pair();
        let mem = FleetMemory::new();
        let ev = evaluate(
            &cur,
            None,
            &joins_with_sink((0, 1000)),
            &FleetConfig::default(),
            &mem,
        );
        assert_eq!(ev.assessments[0].verdict, Verdict::NoMove);
    }

    #[test]
    fn same_step_polls_do_not_count_as_two() {
        let (prev, mut cur) = surplus_pair();
        cur.sim_step = prev.sim_step;
        let mem = FleetMemory::new();
        let ev = evaluate(
            &cur,
            Some(&prev),
            &joins_with_sink((0, 1000)),
            &FleetConfig::default(),
            &mem,
        );
        assert_eq!(ev.assessments[0].verdict, Verdict::NoMove);
    }

    #[test]
    fn hand_touched_tower_keeps_adds_loses_removals() {
        let (prev, cur) = surplus_pair();
        let mut mem = FleetMemory::new();
        mem.hand_touched.insert(11);
        let ev = evaluate(
            &cur,
            Some(&prev),
            &joins_with_sink((0, 1000)),
            &FleetConfig::default(),
            &mem,
        );
        let a = &ev.assessments[0];
        assert_eq!(a.verdict, Verdict::NoMove);
        assert!(a.suppressed.iter().any(|s| s.contains("hand-managed")));
    }

    #[test]
    fn memory_detects_a_hand_raise() {
        let mut mem = FleetMemory::new();
        let (prev, mut cur) = surplus_pair();
        assert!(mem.observe(prev, 100));
        cur.towers[0].trucks_total = 4; // rose outside the tool
        assert!(mem.observe(cur, 200));
        assert!(mem.hand_touched.contains(&11));
        assert_eq!(mem.eval_count, 2);
    }

    #[test]
    fn cooldown_suppresses_a_repeat() {
        let cur = starving_cur();
        let mut mem = FleetMemory::new();
        mem.eval_count = 3;
        mem.last_reco.insert((11, "TruckT2".to_string(), 'a'), 2);
        let ev = evaluate(
            &cur,
            None,
            &joins_with_sink((0, 1000)),
            &FleetConfig::default(),
            &mem,
        );
        let a = &ev.assessments[0];
        assert_eq!(a.verdict, Verdict::NoMove);
        assert!(a.suppressed.iter().any(|s| s.contains("cooldown")));
    }

    #[test]
    fn paused_game_is_observe_only() {
        let mut cur = starving_cur();
        cur.sim_paused = true;
        let mem = FleetMemory::new();
        let ev = evaluate(
            &cur,
            None,
            &joins_with_sink((0, 1000)),
            &FleetConfig::default(),
            &mem,
        );
        assert_eq!(ev.assessments[0].verdict, Verdict::ObserveOnly);
        assert!(ev.reco_keys.is_empty());
    }

    #[test]
    fn churn_ceiling_caps_recommendations() {
        // Three equally starving towers, ceiling 2, plenty of pool.
        let mk_tower = |id: i64| {
            tower(
                id,
                vec![excavator(20 + id, "WaitingForTruck", 3600, 20)],
                1,
                vec![501],
                false,
            )
        };
        let cur = payload(
            5000,
            false,
            vec![mk_tower(11), mk_tower(12), mk_tower(13)],
            vec![],
            json!({"TruckT2": 12}),
        );
        let mem = FleetMemory::new();
        let ev = evaluate(
            &cur,
            None,
            &joins_with_sink((0, 1000)),
            &FleetConfig::default(),
            &mem,
        );
        let adds = ev
            .assessments
            .iter()
            .filter(|a| matches!(a.verdict, Verdict::Add { .. }))
            .count();
        assert_eq!(adds, 2);
        assert!(ev
            .assessments
            .iter()
            .any(|a| a.suppressed.iter().any(|s| s.contains("ceiling"))));
    }

    #[test]
    fn zero_remaining_work_vetoes_add_and_is_not_unknown() {
        // Designations+deposits present; the tower's only
        // attributed designation is fulfilled, no deposits.
        let cur = starving_cur();
        let storages = json!({"storages": [
            {"id": 501, "proto": "StorageLooseT2", "product": "Product_IronOre",
             "quantity": 0, "capacity": 1000}
        ]});
        let designations = json!({"designations": [
            {"kind": "mining", "proto": "MiningDesignator", "origin": [4, 4],
             "area": {"minX": 4, "minY": 4, "maxXExcl": 8, "maxYExcl": 8},
             "sizeTiles": 16, "minTargetHeight": 6, "maxTargetHeight": 6,
             "corners": [6, 6, 6, 6], "centerRaw": 393216,
             "isFulfilled": true, "jobsAssigned": 0}
        ]});
        let deposits =
            json!({"materials": [], "deposits": [], "truncated": false, "scannedTiles": 100});
        let joins = build_joins(Some(&storages), Some(&designations), Some(&deposits));
        let mem = FleetMemory::new();
        let ev = evaluate(&cur, None, &joins, &FleetConfig::default(), &mem);
        let a = &ev.assessments[0];
        assert_eq!(a.remaining, Some(0));
        assert_eq!(a.verdict, Verdict::NoMove);
        assert!(a.suppressed.iter().any(|s| s.contains("remaining work")));
    }

    #[test]
    fn unknown_remaining_is_never_zero() {
        // No work payloads at all: remaining stays unknown and an
        // otherwise-valid add still fires (sink known good).
        let cur = starving_cur();
        let mem = FleetMemory::new();
        let ev = evaluate(
            &cur,
            None,
            &joins_with_sink((0, 1000)),
            &FleetConfig::default(),
            &mem,
        );
        assert_eq!(ev.assessments[0].remaining, None);
        assert!(matches!(ev.assessments[0].verdict, Verdict::Add { .. }));
    }

    #[test]
    fn config_parse_reads_fleet_section_only() {
        let cfg = parse_fleet_toml(
            "[game]\nreserve_free_trucks = 9\n[fleet]\nreserve_free_trucks = 3\ndwell_steps = 400 # steps\nadd_threshold = 1.5\n",
        );
        assert_eq!(cfg.reserve_free, 3);
        assert_eq!(cfg.dwell_steps, 400);
        assert_eq!(cfg.add_threshold, 1.5);
        assert_eq!(cfg.cooldown_evals, 2);
    }

    // ---- Stage A.5: activity tracking ----

    /// A truck with the 0.6.8 fields, tunable per test.
    fn truck2(
        id: i64,
        assigned: Option<i64>,
        job: Value,
        moving: bool,
        cargo: i64,
        pos: [i64; 2],
    ) -> Value {
        let mut v = truck(
            id,
            assigned,
            !job.is_null() && job["isTrue"] == json!(true),
            assigned.is_none(),
        );
        v["job"] = job;
        v["isMoving"] = json!(moving);
        v["lifetimeDistanceRaw"] = json!(if moving { id * 1000 } else { 0 });
        v["cargoQty"] = json!(cargo);
        v["cargoProduct"] = if cargo > 0 {
            json!("IronOre")
        } else {
            Value::Null
        };
        v["isEmpty"] = json!(cargo == 0);
        v["pos"] = json!([pos[0], pos[1]]);
        if !v["job"].is_null() {
            v["hasTrueJob"] = v["job"]["isTrue"].clone();
            v["jobsCount"] = json!(1);
        }
        v
    }

    fn delivery_job(id: i64) -> Value {
        json!({"id": id, "class": "CargoDeliveryJob", "isTrue": true,
               "info": "Delivering 40 Iron ore to StorageLooseT2",
               "cargoProduct": "IronOre", "cargoQty": 40})
    }

    fn classify(mem: &FleetMemory, cur: &FleetPayload, id: i64) -> VehicleActivity {
        let v = cur.vehicles.iter().find(|x| x.id == id).unwrap();
        let ex = cur
            .towers
            .iter()
            .flat_map(|t| t.excavators.iter())
            .find(|e| e.id == id);
        classify_activity(
            v,
            ex,
            mem.activity.get(&id),
            cur.sim_step,
            cur.steps_per_second,
            &FleetConfig::default(),
        )
    }

    #[test]
    fn activity_working_moving_and_job_stationary() {
        let mut mem = FleetMemory::new();
        let p1 = payload(
            1000,
            false,
            vec![],
            vec![
                truck2(51, Some(11), delivery_job(7), true, 40, [5, 5]),
                truck2(52, Some(11), delivery_job(8), false, 40, [6, 6]),
            ],
            json!({}),
        );
        assert!(mem.observe(p1.clone(), 100));
        let p2 = payload(
            1100,
            false,
            vec![],
            vec![
                truck2(51, Some(11), delivery_job(7), true, 40, [9, 5]),
                truck2(52, Some(11), delivery_job(8), false, 40, [6, 6]),
            ],
            json!({}),
        );
        assert!(mem.observe(p2.clone(), 200));
        assert_eq!(classify(&mem, &p2, 51).slug, "working-moving");
        let still = classify(&mem, &p2, 52);
        assert_eq!(still.slug, "job-stationary");
        assert!(still
            .evidence
            .iter()
            .any(|e| e.contains("CargoDeliveryJob")));
    }

    #[test]
    fn activity_assigned_idle_convicted_only_after_threshold_and_polls() {
        let mut mem = FleetMemory::new();
        let mk = |step: i64| {
            payload(
                step,
                false,
                vec![],
                vec![truck2(61, Some(11), Value::Null, false, 0, [5, 5])],
                json!({}),
            )
        };
        assert!(mem.observe(mk(1000), 100));
        // Second poll, spell only 100 steps: not yet provable.
        assert!(mem.observe(mk(1100), 200));
        let early = classify(&mem, &mem.last.clone().unwrap(), 61);
        assert_eq!(early.slug, "insufficient");
        assert!(mem.observe(mk(1300), 300));
        assert!(mem.observe(mk(1700), 400));
        let cur = mem.last.clone().unwrap();
        let act = classify(&mem, &cur, 61);
        assert_eq!(act.slug, "idle-assigned");
        assert_eq!(act.idle_for_steps, Some(700));
    }

    #[test]
    fn activity_free_and_loaded_idle_classes() {
        let mut mem = FleetMemory::new();
        let mk = |step: i64| {
            payload(
                step,
                false,
                vec![],
                vec![
                    truck2(71, None, Value::Null, false, 0, [5, 5]),
                    truck2(72, Some(11), Value::Null, false, 25, [6, 6]),
                ],
                json!({}),
            )
        };
        for (i, step) in [1000, 1200, 1400, 1700].iter().enumerate() {
            assert!(mem.observe(mk(*step), 100 + i as u64 * 100));
        }
        let cur = mem.last.clone().unwrap();
        assert_eq!(classify(&mem, &cur, 71).slug, "idle-free");
        assert_eq!(classify(&mem, &cur, 72).slug, "loaded-idle");
    }

    #[test]
    fn activity_gap_breaks_the_spell() {
        let mut mem = FleetMemory::new();
        let mk = |step: i64| {
            payload(
                step,
                false,
                vec![],
                vec![truck2(81, Some(11), Value::Null, false, 0, [5, 5])],
                json!({}),
            )
        };
        // Dense polls, then one 5000-step unobserved gap (over
        // the 1800 default), then more dense polls: the spell
        // must read unproven, never silently counted.
        assert!(mem.observe(mk(1000), 100));
        assert!(mem.observe(mk(1200), 200));
        assert!(mem.observe(mk(6200), 300));
        assert!(mem.observe(mk(6400), 400));
        let cur = mem.last.clone().unwrap();
        let act = classify(&mem, &cur, 81);
        assert_eq!(act.slug, "insufficient");
        assert!(act
            .evidence
            .iter()
            .any(|e| e.contains("continuity is unproven")));
    }

    #[test]
    fn activity_refuel_disabled_unspawned_are_not_idle() {
        let mut mem = FleetMemory::new();
        let mut refuel = truck2(91, Some(11), Value::Null, false, 0, [5, 5]);
        refuel["needsRefueling"] = json!(true);
        let mut disabled = truck2(92, Some(11), Value::Null, false, 0, [6, 6]);
        disabled["isEnabled"] = json!(false);
        let mut ghost = truck2(93, Some(11), Value::Null, false, 0, [7, 7]);
        ghost["isSpawned"] = json!(false);
        let p = payload(
            1000,
            false,
            vec![],
            vec![refuel, disabled, ghost],
            json!({}),
        );
        assert!(mem.observe(p.clone(), 100));
        assert_eq!(classify(&mem, &p, 91).slug, "refuel");
        assert_eq!(classify(&mem, &p, 92).slug, "disabled");
        assert_eq!(classify(&mem, &p, 93).slug, "unspawned");
    }

    #[test]
    fn activity_transitions_are_recorded() {
        let mut mem = FleetMemory::new();
        let p1 = payload(
            1000,
            false,
            vec![],
            vec![truck2(95, Some(11), Value::Null, false, 0, [5, 5])],
            json!({}),
        );
        assert!(mem.observe(p1, 100));
        let p2 = payload(
            1100,
            false,
            vec![],
            vec![truck2(95, None, delivery_job(3), true, 40, [8, 5])],
            json!({}),
        );
        assert!(mem.observe(p2, 200));
        let t = mem.activity.get(&95).unwrap();
        let texts: Vec<&str> = t.events.iter().map(|e| e.text.as_str()).collect();
        assert!(
            texts.iter().any(|s| s.starts_with("Job gained")),
            "{texts:?}"
        );
        assert!(
            texts.iter().any(|s| s.starts_with("Cargo loaded")),
            "{texts:?}"
        );
        assert!(
            texts.iter().any(|s| s.starts_with("Assignment changed")),
            "{texts:?}"
        );
        assert!(texts.iter().any(|s| s == &"Movement started"), "{texts:?}");
    }

    #[test]
    fn activity_config_keys_parse() {
        let cfg = parse_fleet_toml(
            "[fleet]\nidle_threshold_steps = 900\nmin_idle_polls = 5\nmax_gap_steps = 2400\n",
        );
        assert_eq!(cfg.idle_threshold_steps, 900);
        assert_eq!(cfg.min_idle_polls, 5);
        assert_eq!(cfg.max_gap_steps, 2400);
    }

    #[test]
    fn job_block_parses_and_defaults_absent() {
        let p = payload(
            1000,
            false,
            vec![],
            vec![
                truck2(97, Some(11), delivery_job(3), false, 40, [5, 5]),
                truck(98, Some(11), false, false),
            ],
            json!({}),
        );
        let with = &p.vehicles[0];
        let job = with.job.as_ref().expect("job block parsed");
        assert_eq!(job.class, "CargoDeliveryJob");
        assert_eq!(job.id, 3);
        assert!(job.is_true);
        assert_eq!(job.cargo_qty, Some(40));
        assert_eq!(with.cargo_product.as_deref(), Some("IronOre"));
        assert_eq!(with.jobs_count, 1);
        let without = &p.vehicles[1];
        assert!(without.job.is_none());
        assert!(!without.is_moving);
    }
}
