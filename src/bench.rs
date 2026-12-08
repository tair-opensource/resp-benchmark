use awaitgroup::WaitGroup;
use colored::Colorize;
use std::io::{IsTerminal, Write};
use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::{select, task};

use crate::BenchmarkResult;
use crate::auto_connection::{AutoConnection, ConnLimiter};
use crate::client::{Client, ClientConfig};
use crate::command::CommandGenerator;
use crate::shared_context::SharedContext;
use governor::{DefaultDirectRateLimiter, Jitter, Quota};

pub struct Case {
    pub command: Box<dyn CommandGenerator>,
    pub connections: u64,
    pub count: u64,
    pub target: u64,
    pub seconds: u64,
    pub pipeline: u64,
    pub short_connection: bool,
    pub timestamps: bool,
    pub report_interval_ms: u64,
}

impl Clone for Case {
    fn clone(&self) -> Self {
        Self {
            command: self.command.clone_box(),
            connections: self.connections,
            count: self.count,
            target: self.target,
            seconds: self.seconds,
            pipeline: self.pipeline,
            short_connection: self.short_connection,
            timestamps: self.timestamps,
            report_interval_ms: self.report_interval_ms,
        }
    }
}

fn format_utc_timestamp_from_millis(total_ms: u128) -> String {
    let total_secs = (total_ms / 1_000) as i64;
    let millis = (total_ms % 1_000) as u32;
    let days = total_secs.div_euclid(86_400);
    let secs_of_day = total_secs.rem_euclid(86_400);
    let hour = secs_of_day / 3_600;
    let minute = (secs_of_day % 3_600) / 60;
    let second = secs_of_day % 60;

    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm)
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);

    format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z", year, m, d, hour, minute, second, millis)
}

fn format_utc_now() -> String {
    let ms = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis();
    format_utc_timestamp_from_millis(ms)
}

fn resolve_core_ids(requested: &[u16]) -> Result<Vec<core_affinity::CoreId>, String> {
    let available = core_affinity::get_core_ids().ok_or_else(|| "Failed to query available CPU core IDs".to_string())?;
    let mut resolved = Vec::with_capacity(requested.len());
    for &id in requested {
        if let Some(&core_id) = available.iter().find(|c| c.id == id as usize) {
            resolved.push(core_id);
        } else {
            let avail_ids: Vec<usize> = available.iter().map(|c| c.id).collect();
            return Err(format!("CPU core {} is not in the current affinity mask (available cores: {:?})", id, avail_ids));
        }
    }
    Ok(resolved)
}

async fn run_commands_on_single_thread(
    conn_limiter: Arc<ConnLimiter>,
    qps_limiter: Arc<Option<DefaultDirectRateLimiter>>,
    config: ClientConfig,
    case: Case,
    context: SharedContext,
) {
    let local = task::LocalSet::new();
    for _ in 0..conn_limiter.total_conn {
        let conn_limiter = conn_limiter.clone();
        let qps_limiter = qps_limiter.clone();
        let config = config.clone();
        let case = case.clone();
        let mut context = context.clone();
        local.spawn_local(async move {
            let mut cmd = case.command.clone_box();
            let conn_limiter = conn_limiter.clone();
            select! {
                _ = conn_limiter.wait_new_conn() => {}
                _ = context.wait_stop() => {
                    return;
                }
            }

            let mut client: Option<Client> = None;
            let mut database = None;
            loop {
                let db = match database.or_else(|| context.next_database()) {
                    Some(db) => db,
                    None => {
                        context.stop();
                        break;
                    }
                };
                let pipeline_cnt = context.fetch(db, case.pipeline);
                if pipeline_cnt == 0 {
                    // This database is exhausted. Reuse the connection for another
                    // database so even a single worker can finish all quotas.
                    database = None;
                    continue;
                }

                if let Some(limiter) = qps_limiter.as_ref() {
                    let n = NonZeroU32::new(u32::try_from(pipeline_cnt).unwrap_or(u32::MAX).max(1)).unwrap();
                    let jitter_us = 1_000_000_u64
                        .saturating_mul(conn_limiter.total_conn)
                        .saturating_mul(pipeline_cnt)
                        / case.target;
                    let j = Jitter::up_to(Duration::from_micros(jitter_us.min(100_000)));
                    if case.count == 0 {
                        select! {
                            _ = limiter.until_n_ready_with_jitter(n, j) => {}
                            _ = context.wait_stop() => {
                                break;
                            }
                        }
                    } else {
                        let _ = limiter.until_n_ready_with_jitter(n, j).await;
                    }
                }

                if database != Some(db) {
                    match client.as_mut() {
                        Some(client) => client.select_database(config.dbids[db]).await,
                        None => {
                            // The Redis client selects the database during connection setup.
                            client = Some(config.get_client(config.dbids[db]).await);
                        }
                    }
                    database = Some(db);
                }

                let mut p = Vec::with_capacity(pipeline_cnt as usize);
                for _ in 0..pipeline_cnt {
                    if context.is_loading {
                        p.push(cmd.gen_cmd_with_lock());
                    } else {
                        p.push(cmd.gen_cmd());
                    }
                }
                let instant = Instant::now();
                let should_count = client.as_mut().unwrap().run_commands(p).await;
                let duration = instant.elapsed().as_micros() as u64;

                if case.short_connection {
                    client = None;
                    database = None;
                }
                if should_count {
                    context.histogram.record_n(duration, pipeline_cnt);
                } else {
                    context.record_throttled(pipeline_cnt);
                }
            }
        });
    }
    local.await;
}

fn wait_finish(
    case: &Case,
    mut auto_connection: AutoConnection,
    mut context: SharedContext,
    mut wg: WaitGroup,
    quiet: bool,
    use_ansi: bool,
) -> BenchmarkResult {
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let mut result = BenchmarkResult::default();

    rt.block_on(async {
        let histogram = context.histogram.clone();
        // calc overall qps
        let mut overall_time = Instant::now();
        let mut overall_cnt_overhead = 0u64;
        // for log
        let report_interval = if case.report_interval_ms > 0 {
            Duration::from_millis(case.report_interval_ms)
        } else if use_ansi {
            Duration::from_millis(233)
        } else {
            Duration::from_millis(1_000)
        };
        let tick_ms = report_interval.as_millis().clamp(20, 233) as u64;
        let mut interval = tokio::time::interval(Duration::from_millis(tick_ms));
        interval.tick().await;

        let mut log_instance = Instant::now();
        let mut log_last_cnt = histogram.cnt();

        if auto_connection.ready {
            context.start_timer();
            overall_time = Instant::now();
            overall_cnt_overhead = 0;
        }

        let line_prefix = if use_ansi { "\x1B[F\x1B[2K" } else { "" };

        loop {
            select! {
                _ = interval.tick() => {}
                _ = wg.wait() => { break; }
            }
            if log_instance.elapsed() >= report_interval {
                let cnt = histogram.cnt();
                let delta_secs = log_instance.elapsed().as_secs_f64();
                let qps = if delta_secs > 0.0 {
                    cnt.saturating_sub(log_last_cnt) as f64 / delta_secs
                } else {
                    0.0
                };
                let conn: u64 = auto_connection.active_conn();
                if auto_connection.ready {
                    let elapsed = overall_time.elapsed().as_secs_f64();
                    result.qps = if elapsed > 0.0 {
                        cnt.saturating_sub(overall_cnt_overhead) as f64 / elapsed
                    } else {
                        0.0
                    };
                }
                if !quiet {
                    let ts_prefix = if case.timestamps {
                        format!("[{}] ", format_utc_now())
                    } else {
                        String::new()
                    };
                    if context.is_loading {
                        println!("{}{}Data loading qps: {:.0}, {:.2}%", line_prefix, ts_prefix, qps, cnt as f64 / case.count as f64 * 100f64);
                    } else {
                        println!("{}{}qps: {:.0}(overall {:.0}), conn: {}, {}", line_prefix, ts_prefix, qps, result.qps, conn, histogram);
                    }
                    let _ = std::io::stdout().flush();
                }
                log_last_cnt = cnt;
                log_instance = Instant::now();
            }
            if !auto_connection.ready {
                auto_connection.adjust(&histogram);
                if auto_connection.ready {
                    overall_cnt_overhead = histogram.cnt();
                    overall_time = Instant::now();
                    context.start_timer();
                }
            }
        }

        let conn: u64 = auto_connection.active_conn();
        let final_cnt = histogram.cnt();
        let elapsed_seconds = overall_time.elapsed().as_secs_f64();
        let effective_cnt = final_cnt.saturating_sub(overall_cnt_overhead);
        result.qps = if elapsed_seconds > 0.0 {
            effective_cnt as f64 / elapsed_seconds
        } else {
            0.0
        };
        result.count = final_cnt;
        result.elapsed_seconds = elapsed_seconds;
        result.avg_latency_ms = histogram.avg() as f64 / 1_000.0;
        result.p50_latency_ms = histogram.percentile(0.50) as f64 / 1_000.0;
        result.p95_latency_ms = histogram.percentile(0.95) as f64 / 1_000.0;
        result.p99_latency_ms = histogram.percentile(0.99) as f64 / 1_000.0;
        result.p999_latency_ms = histogram.percentile(0.999) as f64 / 1_000.0;
        result.max_latency_ms = histogram.max() as f64 / 1_000.0;
        result.connections = conn;
        result.throttled = context.throttled_count();

        if !quiet {
            let ts_prefix = if case.timestamps {
                format!("[{}] ", format_utc_now())
            } else {
                String::new()
            };
            if context.is_loading {
                println!("{}{}Data loaded, qps: {:.0}, time elapsed: {:.2}s\n", line_prefix, ts_prefix, result.qps, elapsed_seconds);
            } else {
                println!("{}{}qps: {:.0}, conn: {}, {}\n", line_prefix, ts_prefix, result.qps, conn, histogram);
            }
            let _ = std::io::stdout().flush();
        }
    });
    result
}

pub fn do_benchmark(client_config: ClientConfig, cores: Vec<u16>, case: Case, load: bool, quiet: bool) -> Result<BenchmarkResult, String> {
    let resolved_cores = resolve_core_ids(&cores)?;
    let use_ansi = std::io::stdout().is_terminal() && !case.timestamps;

    if !quiet {
        let print_kv = |k: &str, v: String| {
            if use_ansi {
                println!("{}: {}", k.bold().blue(), v);
            } else {
                println!("{}: {}", k, v);
            }
        };
        if use_ansi {
            println!("{}: {}", "command".bold().blue(), case.command.to_string().green().bold());
        } else {
            println!("command: {}", case.command.to_string());
        }
        print_kv("connections", if case.connections == 0 { "auto".to_string() } else { case.connections.to_string() });
        print_kv("count", case.count.to_string());
        print_kv("target", if case.target == 0 { "unlimited".to_string() } else { case.target.to_string() });
        print_kv("seconds", case.seconds.to_string());
        print_kv("pipeline", case.pipeline.to_string());
        print_kv("short_connection", case.short_connection.to_string());
        print_kv("dbids", format!("{:?}", client_config.dbids));
    }

    // calc connections
    let auto_connection = AutoConnection::new(case.connections, resolved_cores.len() as u64);

    // calc target qps
    let qps_limiter = Arc::new(if case.target > 0 {
        let target_u32 = u32::try_from(case.target).unwrap_or(u32::MAX);
        let burst_u32 = u32::try_from(case.pipeline.max(1)).unwrap_or(u32::MAX).max(target_u32);
        let quota = Quota::per_second(NonZeroU32::new(target_u32).unwrap())
            .allow_burst(NonZeroU32::new(burst_u32).unwrap());
        let limiter = DefaultDirectRateLimiter::direct(quota);
        let _ = limiter.check_n(NonZeroU32::new(burst_u32).unwrap());
        Some(limiter)
    } else {
        None
    });

    let mut thread_handlers = Vec::new();
    let wg = WaitGroup::new();
    let context = SharedContext::new(case.count, case.seconds, load, client_config.dbids.len());
    for (inx, core_id) in resolved_cores.into_iter().enumerate() {
        let client_config = client_config.clone();
        let case = case.clone();
        let context = context.clone();
        let wk = wg.worker();
        let conn_limiter = auto_connection.limiters[inx].clone();
        let qps_limiter = qps_limiter.clone();
        let thread_handler = std::thread::spawn(move || {
            core_affinity::set_for_current(core_id); // not work on Apple Silicon
            let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
            rt.block_on(async {
                run_commands_on_single_thread(conn_limiter, qps_limiter, client_config, case, context).await;
                wk.done();
            });
        });
        thread_handlers.push(thread_handler);
    }

    // log thread
    let result = wait_finish(&case, auto_connection, context, wg, quiet, use_ansi);

    // join all threads
    for thread_handler in thread_handlers {
        loop {
            if thread_handler.is_finished() {
                thread_handler.join().unwrap();
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_known_utc_timestamps() {
        assert_eq!(format_utc_timestamp_from_millis(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(format_utc_timestamp_from_millis(1_796_702_172_345), "2026-12-08T03:56:12.345Z");
    }

    #[test]
    fn resolves_available_core_ids_by_physical_id() {
        let available = core_affinity::get_core_ids().unwrap();
        let first = available[0].id as u16;
        let resolved = resolve_core_ids(&[first]).unwrap();
        assert_eq!(resolved.len(), 1);
        assert_eq!(resolved[0].id, first as usize);

        let err = resolve_core_ids(&[u16::MAX]).unwrap_err();
        assert!(err.contains("affinity mask"), "unexpected error: {}", err);
    }
}
