//! Deterministic synthetic journeys on real routing edges. They explicitly
//! do not measure real road accuracy, speeds, traffic or pickup legality.
use super::*;

#[derive(Debug, Serialize)]
pub struct Scenario {
    pub id: String,
    pub region: String,
    pub graph_sha256: String,
    pub origin: Position,
    pub destination: Position,
    pub routes: Vec<Plan>,
    pub frames: Vec<Frame>,
    pub synthetic: bool,
}

#[derive(Serialize)]
pub struct Pack {
    pub schema: u32,
    pub scenarios: Vec<Scenario>,
}

pub fn limits() -> SearchLimits {
    SearchLimits {
        max_expanded: 600_000,
        max_examined: 4_000_000,
        max_segments: 12_000,
    }
}

/// Inject small deterministic lateral errors. Elapsed times come from the
/// static edge model; the matching algorithm sees only the observations.
pub fn samples(route: &Route, start_ms: u64) -> Result<Vec<Fix>, RouteError> {
    let mut samples = Vec::new();
    let mut at = 0.;
    let mut t = 0.;
    let mut d = 0.;
    for s in &route.segments {
        let end = d + s.distance_m;
        let bearing = s.from.bearing_deg(s.to).rem_euclid(360.);
        let velocity = s.baseline_speed_kmh / 3.6;
        while at < end && at < route.distance_m - 1. {
            if samples.len() >= 6000 {
                return Err(RouteError::OutputBudget);
            }
            let frac = ((at - d) / s.distance_m).clamp(0., 1.);
            let mut p = s
                .from
                .between(s.to, frac)
                .ok_or(RouteError::Invariant("sample position"))?;
            let offset = (samples.len() as f64 * 2.33).sin() * 1.35;
            p.lon += offset * bearing.to_radians().cos() / (111_320. * p.lat.to_radians().cos());
            p.lat -= offset * bearing.to_radians().sin() / 111_320.;
            let t_ms = start_ms
                .saturating_add(((t + s.baseline_duration_s * frac) * 1000.).round() as u64);
            let tail = route.distance_m - at;
            samples.push(Fix {
                p,
                t_ms,
                accuracy_m: 2.8,
                course_deg: Some(bearing),
                speed_mps: Some(if tail < 12. { 3. } else { velocity }),
            });
            if tail < 6. {
                return Ok(samples);
            }
            at = (at + (velocity * 1.45).clamp(7., 31.)).min(route.distance_m - 3.);
        }
        d = end;
        t += s.baseline_duration_s;
    }
    Ok(samples)
}

pub fn generate(
    router: &Router<'_>,
    r: &Request,
    id: &str,
    excursion: Option<Position>,
    alternative: bool,
) -> Result<Scenario, RouteError> {
    let mut nav = Navigation::start(router, r, limits(), alternative)?;
    let mut plans = vec![nav.plan().clone()];
    let mut fixes = if let Some(destination) = excursion {
        let drive = Request {
            destination,
            ..r.clone()
        }
        .checked(router)?;
        samples(&router.route_with_limits(drive, limits())?, 0)?
    } else {
        samples(nav.route(), 0)?
    };
    let mut frames = vec![];
    if id == "city" && fixes.len() > 15 {
        let n = fixes.len() / 3;
        fixes[n].accuracy_m = 80.;
        for fix in &mut fixes[n + 1..] {
            fix.t_ms += 10_000;
        }
    }
    let mut cursor = 0;
    while let Some(&f) = fixes.get(cursor) {
        cursor += 1;
        let (frame, pending) = nav.observe(router, f)?;
        let done = frame.state == Status::Arrived;
        frames.push(frame);
        if done {
            break;
        }
        if let Some(ticket) = pending {
            if excursion.is_some() && plans.len() == 1 {
                let proposal = ticket.calculate(router, limits())?;
                if !nav.install(proposal) {
                    return Err(RouteError::SearchBudget);
                }
                plans.push(nav.plan().clone());
                let last = frames
                    .last()
                    .ok_or(RouteError::Invariant("no replay frame"))?;
                frames.push(Frame {
                    state: Status::Rerouted,
                    t_ms: last.t_ms + 1,
                    route: 1,
                    remaining_m: nav.plan().distance_m,
                    remaining_s: nav.plan().duration_s,
                    ..last.clone()
                });
                // The first point is the same observation that triggered the
                // replan. Never feed it into the matcher twice.
                fixes = samples(nav.route(), f.t_ms)?;
                cursor = 1;
            } else {
                nav.cancel_replan();
            }
        }
    }
    if excursion.is_some() && plans.len() != 2 {
        return Err(RouteError::Invariant("detour failed to replan"));
    }
    if frames.is_empty() {
        return Err(RouteError::NoRoute);
    }
    Ok(Scenario {
        id: id.to_owned(),
        region: r.region.clone(),
        graph_sha256: r.graph_sha256.clone(),
        origin: r.origin,
        destination: r.destination,
        routes: plans,
        frames,
        synthetic: true,
    })
}
