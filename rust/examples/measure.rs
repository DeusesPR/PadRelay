//! Offline `Mapper::update` benchmark.
//!
//! Reports processing time of synthetic frames. It is not controller input
//! latency. No devices, drivers, sleeps, or OS configuration changes.

#[path = "measure/count.rs"]
mod count;
#[path = "measure/script.rs"]
mod script;

use script::{Plan, WARMUP_FRAMES, Workload};
use std::process::ExitCode;

const NOTE: &str = "\
Mapper::update processing time on synthetic frames; not controller input latency. \
ns/report is the steady batch elapsed time divided by update count (frame synthesis is outside the clock). \
p50/p95/p99 are nearest-rank percentiles of separately timed updates on this run only. \
Clock reads and a short sample make the tail noisy; do not treat p95 or p99 as a latency SLO. \
--smoke uses a small n, so p99 is only a few observations.";

struct Opts {
    csv: bool,
    smoke: bool,
    samples: usize,
    players: Vec<usize>,
}

struct Row {
    workload: &'static str,
    players: usize,
    reports: u64,
    batch_elapsed_ns: u64,
    ns_per_report: u64,
    p50_ns: u64,
    p95_ns: u64,
    p99_ns: u64,
    min_ns: u64,
    max_ns: u64,
    allocs: u64,
    deallocs: u64,
    alloc_bytes: u64,
    checksum: u64,
    desktop_keys: bool,
    metadata_json: String,
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("measure: {err}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let opts = parse_args()?;
    count::prove_isolated()?;
    let mut rows = Vec::new();
    for &workload in &Workload::ALL {
        for &players in &opts.players {
            rows.push(measure_one(&opts, workload, players)?);
        }
    }
    if opts.csv {
        eprintln!("{NOTE}");
        print_csv(&rows);
    } else {
        print_human(&opts, &rows);
    }
    Ok(())
}

fn measure_one(opts: &Opts, workload: Workload, players: usize) -> Result<Row, String> {
    let plan = Plan::prepare(workload, players)?;
    plan.probe()?;
    let frames = frames_for(opts.samples, players);
    let reports = frames.saturating_mul(u64::try_from(players).expect("players"));

    let mut first = plan.session();
    first.warmup();
    let (checksum_a, alloc_a) = first.count_updates(frames);

    let mut second = plan.session();
    second.warmup();
    let (checksum_b, alloc_b) = second.count_updates(frames);
    if checksum_a != checksum_b || alloc_a != alloc_b {
        return Err(format!(
            "{} players={players} steady passes disagreed: checksum {checksum_a:#x}/{checksum_b:#x} allocs {}/{} bytes {}/{}",
            workload.name(),
            alloc_a.allocs,
            alloc_b.allocs,
            alloc_a.bytes,
            alloc_b.bytes
        ));
    }

    let mut batched = plan.session();
    batched.warmup();
    let (checksum_c, batch_elapsed_ns) = batched.batch(frames);
    if checksum_c != checksum_a {
        return Err(format!(
            "{} players={players} batch checksum {checksum_c:#x} did not match the steady pass {checksum_a:#x}",
            workload.name()
        ));
    }
    if batch_elapsed_ns == 0 {
        return Err(format!(
            "{} players={players} batch elapsed time was zero",
            workload.name()
        ));
    }

    let mut times = Vec::with_capacity(usize::try_from(reports).unwrap_or(usize::MAX));
    let mut sampled = plan.session();
    sampled.warmup();
    let checksum_d = sampled.timed_samples(frames, &mut times);
    if checksum_d != checksum_a {
        return Err(format!(
            "{} players={players} sample checksum {checksum_d:#x} did not match the steady pass {checksum_a:#x}",
            workload.name()
        ));
    }
    if u64::try_from(times.len()).unwrap_or(u64::MAX) != reports {
        return Err(format!(
            "{} players={players} timed {} samples, expected {reports}",
            workload.name(),
            times.len()
        ));
    }
    times.sort_unstable();
    let min_ns = times[0];
    let max_ns = times[times.len() - 1];
    let p50_ns = nearest_rank(&times, 50);
    let p95_ns = nearest_rank(&times, 95);
    let p99_ns = nearest_rank(&times, 99);
    if p50_ns > p95_ns || p95_ns > p99_ns || min_ns > p50_ns || p99_ns > max_ns {
        return Err(format!(
            "{} players={players} percentiles were unordered: min={min_ns} p50={p50_ns} p95={p95_ns} p99={p99_ns} max={max_ns}",
            workload.name()
        ));
    }

    let ns_per_report = batch_elapsed_ns / reports;
    let metadata_json =
        serde_json::to_string(&sample_meta(opts, workload, players, reports, times.len()))
            .map_err(|err| format!("metadata json: {err}"))?;

    Ok(Row {
        workload: workload.name(),
        players,
        reports,
        batch_elapsed_ns,
        ns_per_report,
        p50_ns,
        p95_ns,
        p99_ns,
        min_ns,
        max_ns,
        allocs: alloc_a.allocs,
        deallocs: alloc_a.deallocs,
        alloc_bytes: alloc_a.bytes,
        checksum: checksum_a,
        desktop_keys: plan.desktop(),
        metadata_json,
    })
}

fn frames_for(samples: usize, players: usize) -> u64 {
    let players = u64::try_from(players).expect("players");
    let samples = u64::try_from(samples).expect("samples");
    samples.div_ceil(players)
}

fn nearest_rank(sorted: &[u64], percent: usize) -> u64 {
    let n = sorted.len();
    let rank = percent.saturating_mul(n).div_ceil(100).max(1);
    sorted[rank - 1]
}

fn sample_meta(
    opts: &Opts,
    workload: Workload,
    players: usize,
    reports: u64,
    percentile_n: usize,
) -> serde_json::Value {
    serde_json::json!({
        "workload": workload.name(),
        "players": players,
        "player_model": "independent Mapper values updated sequentially on this thread",
        "reports": reports,
        "warmup_frames": WARMUP_FRAMES,
        "percentile_n": percentile_n,
        "percentile_method": "nearest-rank",
        "clock": "std::time::Instant",
        "timed": if workload == Workload::CalibratedStickGyro {
            "Mapper::update and Outputs::desktop"
        } else {
            "Mapper::update"
        },
        "desktop_keys": workload == Workload::CalibratedStickGyro,
        "dt_ms_cycle": script::DT_MS,
        "script_id": script::SCRIPT_ID,
        "smoke": opts.smoke,
        "note": NOTE,
    })
}

fn print_human(opts: &Opts, rows: &[Row]) {
    println!("PadRelay Mapper::update benchmark. Not input latency.");
    println!("{NOTE}");
    println!();
    let meta = serde_json::json!({
        "tool": "padrelay-measure",
        "measures": "padrelay::runtime::Mapper::update",
        "not": "input latency",
        "clock": "std::time::Instant",
        "smoke": opts.smoke,
        "samples_requested": opts.samples,
        "player_counts": opts.players,
        "warmup_frames": WARMUP_FRAMES,
        "dt_ms_cycle": script::DT_MS,
        "script_id": script::SCRIPT_ID,
        "allocation_counter": "isolated to each steady Mapper::update; two passes must agree",
        "sleep": false,
        "devices": false,
    });
    println!(
        "{}",
        serde_json::to_string_pretty(&meta).expect("run metadata")
    );
    println!();
    for row in rows {
        println!(
            "{workload} players={players} reports={reports} warmup_frames={warmup} ns_per_report={ns} p50_ns={p50} p95_ns={p95} p99_ns={p99} min_ns={min} max_ns={max} batch_elapsed_ns={batch} allocs={allocs} deallocs={deallocs} alloc_bytes={bytes} checksum={checksum} desktop_keys={desktop}",
            workload = row.workload,
            players = row.players,
            reports = row.reports,
            warmup = WARMUP_FRAMES,
            ns = row.ns_per_report,
            p50 = row.p50_ns,
            p95 = row.p95_ns,
            p99 = row.p99_ns,
            min = row.min_ns,
            max = row.max_ns,
            batch = row.batch_elapsed_ns,
            allocs = row.allocs,
            deallocs = row.deallocs,
            bytes = row.alloc_bytes,
            checksum = row.checksum,
            desktop = row.desktop_keys,
        );
    }
}

fn print_csv(rows: &[Row]) {
    println!(
        "workload,players,reports,warmup_frames,batch_elapsed_ns,ns_per_report,p50_ns,p95_ns,p99_ns,min_ns,max_ns,allocs,deallocs,alloc_bytes,checksum,desktop_keys,metadata_json"
    );
    for row in rows {
        println!(
            "{workload},{players},{reports},{warmup},{batch},{ns},{p50},{p95},{p99},{min},{max},{allocs},{deallocs},{bytes},{checksum},{desktop},{meta}",
            workload = row.workload,
            players = row.players,
            reports = row.reports,
            warmup = WARMUP_FRAMES,
            batch = row.batch_elapsed_ns,
            ns = row.ns_per_report,
            p50 = row.p50_ns,
            p95 = row.p95_ns,
            p99 = row.p99_ns,
            min = row.min_ns,
            max = row.max_ns,
            allocs = row.allocs,
            deallocs = row.deallocs,
            bytes = row.alloc_bytes,
            checksum = row.checksum,
            desktop = row.desktop_keys,
            meta = csv_field(&row.metadata_json),
        );
    }
}

fn csv_field(value: &str) -> String {
    if value.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_string()
    }
}

fn parse_args() -> Result<Opts, String> {
    let mut csv = false;
    let mut smoke = false;
    let mut samples: Option<usize> = None;
    let mut players: Option<Vec<usize>> = None;
    let mut args = std::env::args_os();
    args.next();
    let mut raw = Vec::new();
    for arg in args {
        raw.push(
            arg.into_string()
                .map_err(|_| "arguments must be UTF-8".to_string())?,
        );
    }
    let mut index = 0;
    while index < raw.len() {
        let arg = &raw[index];
        match arg.as_str() {
            "--help" | "-h" => {
                print_help();
                std::process::exit(0);
            }
            "--csv" => csv = true,
            "--smoke" => smoke = true,
            "--samples" => {
                index += 1;
                let value = raw
                    .get(index)
                    .ok_or_else(|| "--samples needs a number".to_string())?;
                let parsed: usize = value
                    .parse()
                    .map_err(|_| format!("--samples {value} is not a positive integer"))?;
                if parsed < 8 {
                    return Err("--samples must be at least 8".to_string());
                }
                samples = Some(parsed);
            }
            "--players" => {
                index += 1;
                let value = raw
                    .get(index)
                    .ok_or_else(|| "--players needs a list such as 1,2,4".to_string())?;
                players = Some(parse_players(value)?);
            }
            other if other.starts_with('-') => {
                return Err(format!("unknown argument {other}"));
            }
            other => return Err(format!("unexpected argument {other}")),
        }
        index += 1;
    }
    Ok(Opts {
        csv,
        smoke,
        samples: samples.unwrap_or(if smoke { 48 } else { 1024 }),
        players: players.unwrap_or_else(|| vec![1, 2, 4]),
    })
}

fn parse_players(value: &str) -> Result<Vec<usize>, String> {
    if value.is_empty() {
        return Err("--players needs 1, 2, and/or 4".to_string());
    }
    let mut players = Vec::new();
    for part in value.split(',') {
        let count: usize = part
            .parse()
            .map_err(|_| format!("--players {value} is not 1, 2, or 4"))?;
        if !matches!(count, 1 | 2 | 4) {
            return Err(format!("player count {count} is not 1, 2, or 4"));
        }
        if players.contains(&count) {
            return Err(format!("player count {count} is repeated"));
        }
        players.push(count);
    }
    if players.is_empty() {
        return Err("--players needs 1, 2, and/or 4".to_string());
    }
    Ok(players)
}

fn print_help() {
    println!(
        "\
Usage: measure [--csv] [--smoke] [--samples N] [--players 1,2,4]

Times padrelay::runtime::Mapper::update for 1, 2, and 4 independent players.
Workloads: idle held, ordinary input, rapid fire with layer changes, and
calibrated high-volume stick/gyro with optional desktop keys.
Frames use a varying simulated millisecond clock. Nothing sleeps, and no
controller, driver, or desktop output is opened.

This is mapper processing time, not input latency.

  --csv            CSV on stdout (the disclaimer is on stderr)
  --smoke          48 timed reports per scenario when --samples is omitted
  --samples N      timed Mapper::update calls per scenario (default 1024, minimum 8)
  --players LIST   subset of 1,2,4 (default 1,2,4)
"
    );
}
