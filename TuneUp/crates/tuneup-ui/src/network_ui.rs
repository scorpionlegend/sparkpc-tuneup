//! Network tab wiring: runs diagnostics (adapter inventory, gateway
//! ping, DNS resolution, TCP latency) on demand and can flush the
//! local DNS cache.

use std::time::{Duration, Instant};

use slint::{ComponentHandle, ModelRc, VecModel};
use tuneup_core::NetworkAdapter;
use tuneup_platform::network;

use crate::{MainWindow, NetworkAdapterRow, NetworkCheckRow};

fn to_adapter_row(a: &NetworkAdapter) -> NetworkAdapterRow {
    let mut detail_parts: Vec<String> = Vec::new();
    if !a.status.is_empty() {
        detail_parts.push(a.status.clone());
    }
    if !a.mac.is_empty() {
        detail_parts.push(a.mac.clone());
    }
    NetworkAdapterRow {
        id: a.name.clone().into(),
        name: a.name.clone().into(),
        detail: detail_parts.join(" · ").into(),
        ipv4: if a.ipv4.is_empty() {
            "No IPv4 address".to_string()
        } else {
            a.ipv4.clone()
        }
        .into(),
        gateway: if a.gateway.is_empty() {
            "—".to_string()
        } else {
            a.gateway.clone()
        }
        .into(),
        dns: if a.dns_servers.is_empty() {
            "Not reported".to_string()
        } else {
            a.dns_servers.join(", ")
        }
        .into(),
    }
}

fn wait_min_visible(started: Instant, min: Duration) {
    let elapsed = started.elapsed();
    if elapsed < min {
        std::thread::sleep(min - elapsed);
    }
}

/// Wires the Network screen. Call once from `create_main_window`.
pub fn init_network(window: &MainWindow) {
    {
        let weak = window.as_weak();
        window.on_run_network_checks(move || {
            let Some(w) = weak.upgrade() else { return };
            if w.get_network_running() || w.get_network_flushing() {
                return;
            }
            w.set_network_status("".into());
            w.set_network_storage_note("".into());
            w.set_network_running(true);
            let started = Instant::now();

            let weak = weak.clone();
            std::thread::spawn(move || {
                let report = network::run_diagnostics();
                wait_min_visible(started, Duration::from_millis(900));
                let failed = report
                    .checks
                    .iter()
                    .filter(|c| c.status == tuneup_core::CheckStatus::Failed)
                    .count();
                let status = if failed > 0 {
                    format!(
                        "Done — checked {} adapters. {failed} check(s) failed; see below.",
                        report.adapters.len()
                    )
                } else {
                    format!(
                        "Done — checked {} adapter(s); all checks passed.",
                        report.adapters.len()
                    )
                };
                let adapter_rows: Vec<NetworkAdapterRow> =
                    report.adapters.iter().map(to_adapter_row).collect();
                let check_rows: Vec<NetworkCheckRow> = report
                    .checks
                    .iter()
                    .map(|c| NetworkCheckRow {
                        id: c.id.clone().into(),
                        title: c.title.clone().into(),
                        detail: c.detail.clone().into(),
                        label: c.status.title().into(),
                        kind: c.status.kind(),
                    })
                    .collect();
                let _ = weak.upgrade_in_event_loop(move |w| {
                    w.set_network_running(false);
                    w.set_network_adapters(ModelRc::new(VecModel::from(adapter_rows)));
                    w.set_network_checks(ModelRc::new(VecModel::from(check_rows)));
                    w.set_network_status(status.into());
                });
            });
        });
    }

    {
        let weak = window.as_weak();
        window.on_flush_network_dns(move || {
            let Some(w) = weak.upgrade() else { return };
            if w.get_network_running() || w.get_network_flushing() {
                return;
            }
            w.set_network_status("".into());
            w.set_network_storage_note("".into());
            w.set_network_flushing(true);

            let weak = weak.clone();
            std::thread::spawn(move || {
                let result = network::flush_dns_cache();
                match &result {
                    Ok(msg) => crate::append_action_log(
                        "network-flush-dns",
                        "DNS cache flushed",
                        msg,
                        true,
                    ),
                    Err(e) => crate::append_action_log(
                        "network-flush-dns",
                        "DNS cache flush failed",
                        e,
                        false,
                    ),
                }
                let _ = weak.upgrade_in_event_loop(move |w| {
                    w.set_network_flushing(false);
                    match result {
                        Ok(msg) => w.set_network_status(format!("Done — {msg}").into()),
                        Err(e) => w.set_network_storage_note(e.into()),
                    }
                });
            });
        });
    }
}
