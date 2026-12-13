//! Network diagnostics: adapter inventory plus active connectivity,
//! DNS and latency probes. Read-only except `flush_dns_cache`, which
//! only clears the local DNS cache.

use std::net::{IpAddr, TcpStream, ToSocketAddrs};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use tuneup_core::{CheckStatus, NetworkAdapter, NetworkCheck, NetworkReport};

/// Probe target for DNS/internet checks.
const PROBE_HOST: &str = "example.com";
const PROBE_PORT: u16 = 443;
const LOOKUP_TIMEOUT: Duration = Duration::from_secs(5);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(4);

/// Run all diagnostics. Blocking (ping + lookups take seconds); call
/// from a worker thread.
pub fn run_diagnostics() -> NetworkReport {
    let adapters = adapters();
    let gateway = adapters
        .iter()
        .find(|a| !a.gateway.is_empty())
        .map(|a| a.gateway.clone())
        .unwrap_or_default();

    let mut checks = Vec::new();
    checks.push(gateway_check(&gateway));
    checks.push(dns_resolution_check());
    checks.push(internet_connectivity_check());
    checks.push(dns_servers_check(&adapters));

    NetworkReport { adapters, checks }
}

/// Clear the local DNS cache. Returns a human-readable confirmation.
pub fn flush_dns_cache() -> Result<String, String> {
    #[cfg(target_os = "windows")]
    {
        flush_dns_windows_elevated()
    }
    #[cfg(target_os = "linux")]
    {
        if run_checked("resolvectl", &["flush-caches"]).is_ok() {
            return Ok("DNS cache flushed (resolvectl).".to_string());
        }
        run_checked("systemd-resolve", &["--flush-caches"])?;
        Ok("DNS cache flushed (systemd-resolve).".to_string())
    }
    #[cfg(target_os = "macos")]
    {
        run_checked("dscacheutil", &["-flushcache"])?;
        run_checked("killall", &["-HUP", "mDNSResponder"])?;
        Ok("DNS cache flushed (dscacheutil + mDNSResponder).".to_string())
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
    {
        Err("Flushing the DNS cache is not available on this platform.".to_string())
    }
}

fn run_output(program: &str, args: &[&str]) -> Result<std::process::Output, String> {
    std::process::Command::new(program)
        .args(args)
        .output()
        .map_err(|e| format!("Could not run {program}: {e}"))
}

#[cfg(target_os = "windows")]
fn flush_dns_windows_elevated() -> Result<String, String> {
    // `ipconfig /flushdns` requires elevation; relaunch it through a
    // standard UAC prompt (same pattern as driver installation).
    let outer = "try { $p = Start-Process ipconfig -Verb RunAs -Wait -PassThru -ArgumentList '/flushdns'; $code = $p.ExitCode; if ($null -eq $code) { exit 21 }; exit $code } catch { exit 20 }";
    let output = run_output(
        "powershell",
        &[
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            outer,
        ],
    )?;
    match output.status.code() {
        Some(0) => Ok("DNS cache flushed (ipconfig /flushdns).".to_string()),
        Some(20) | Some(21) => Err(
            "The elevated flush did not start. If Windows showed a security prompt, it may have been declined."
                .to_string(),
        ),
        Some(code) => Err(format!(
            "ipconfig /flushdns failed (exit {code}); it requires administrator rights on Windows."
        )),
        None => Err("ipconfig /flushdns was terminated unexpectedly.".to_string()),
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn run_checked(program: &str, args: &[&str]) -> Result<String, String> {
    let output = run_output(program, args)?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr.trim().lines().next().unwrap_or("unknown error");
        return Err(format!("{program} {} failed: {detail}", args.join(" ")));
    }
    Ok(String::from_utf8_lossy(&output.stdout).to_string())
}

// ---------------------------------------------------------------------------
// Checks
// ---------------------------------------------------------------------------

fn gateway_check(gateway: &str) -> NetworkCheck {
    if gateway.is_empty() {
        return NetworkCheck {
            id: "gateway".into(),
            title: "Default gateway".into(),
            detail: "No default gateway was reported by this device.".into(),
            status: CheckStatus::NotReported,
        };
    }
    match ping_avg_ms(gateway, 3) {
        Ok((avg_ms, replies)) if replies > 0 => NetworkCheck {
            id: "gateway".into(),
            title: "Default gateway".into(),
            detail: format!(
                "Gateway {gateway} replied to {replies} of 3 pings (avg {avg_ms:.0} ms)."
            ),
            status: if replies >= 2 {
                CheckStatus::Ok
            } else {
                CheckStatus::Warning
            },
        },
        _ => NetworkCheck {
            id: "gateway".into(),
            title: "Default gateway".into(),
            detail: format!(
                "No replies from gateway {gateway} (3 pings). The gateway may block ICMP, be down, or this device may be disconnected."
            ),
            status: CheckStatus::Failed,
        },
    }
}

fn lookup_with_timeout(
    host: &str,
    port: u16,
    timeout: Duration,
) -> Option<(Vec<IpAddr>, Duration)> {
    let owned = host.to_string();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let started = Instant::now();
        let result = (owned.as_str(), port)
            .to_socket_addrs()
            .map(|iter| (iter.map(|a| a.ip()).collect::<Vec<_>>(), started.elapsed()));
        let _ = tx.send(result);
    });
    match rx.recv_timeout(timeout) {
        Ok(Ok((ips, elapsed))) => Some((ips, elapsed)),
        _ => None,
    }
}

fn dns_resolution_check() -> NetworkCheck {
    match lookup_with_timeout(PROBE_HOST, PROBE_PORT, LOOKUP_TIMEOUT) {
        Some((ips, elapsed)) if !ips.is_empty() => {
            let mut unique: Vec<IpAddr> = Vec::new();
            for ip in &ips {
                if !unique.contains(ip) {
                    unique.push(*ip);
                }
            }
            let shown: Vec<String> = unique.iter().take(3).map(|ip| ip.to_string()).collect();
            NetworkCheck {
                id: "dns-resolution".into(),
                title: "DNS resolution".into(),
                detail: format!(
                    "{PROBE_HOST} resolved to {} in {} ms.",
                    shown.join(", "),
                    elapsed.as_millis()
                ),
                status: CheckStatus::Ok,
            }
        }
        _ => NetworkCheck {
            id: "dns-resolution".into(),
            title: "DNS resolution".into(),
            detail: format!(
                "Could not resolve {PROBE_HOST} within {}s. Check your connection and DNS settings.",
                LOOKUP_TIMEOUT.as_secs()
            ),
            status: CheckStatus::Failed,
        },
    }
}

fn internet_connectivity_check() -> NetworkCheck {
    let title = "Internet connectivity (TCP)".to_string();
    let Some((ips, _)) = lookup_with_timeout(PROBE_HOST, PROBE_PORT, LOOKUP_TIMEOUT) else {
        return NetworkCheck {
            id: "internet".into(),
            title,
            detail: format!("Cannot reach {PROBE_HOST} because DNS resolution failed."),
            status: CheckStatus::Failed,
        };
    };
    let Some(addr) = ips.first().copied() else {
        return NetworkCheck {
            id: "internet".into(),
            title,
            detail: format!("Cannot reach {PROBE_HOST} because DNS resolution returned no addresses."),
            status: CheckStatus::Failed,
        };
    };
    let socket = std::net::SocketAddr::new(addr, PROBE_PORT);
    let mut latencies: Vec<f64> = Vec::new();
    for _ in 0..3 {
        let started = Instant::now();
        if TcpStream::connect_timeout(&socket, CONNECT_TIMEOUT).is_ok() {
            latencies.push(started.elapsed().as_secs_f64() * 1000.0);
        }
    }
    if latencies.is_empty() {
        NetworkCheck {
            id: "internet".into(),
            title,
            detail: format!(
                "TCP connections to {PROBE_HOST}:{PROBE_PORT} ({addr}) all failed within {}s each.",
                CONNECT_TIMEOUT.as_secs()
            ),
            status: CheckStatus::Failed,
        }
    } else {
        let avg = latencies.iter().sum::<f64>() / latencies.len() as f64;
        NetworkCheck {
            id: "internet".into(),
            title,
            detail: format!(
                "Connected to {PROBE_HOST}:{PROBE_PORT} {} of 3 times (avg {avg:.0} ms TCP connect).",
                latencies.len()
            ),
            status: if latencies.len() == 3 {
                CheckStatus::Ok
            } else {
                CheckStatus::Warning
            },
        }
    }
}

fn dns_servers_check(adapters: &[NetworkAdapter]) -> NetworkCheck {
    let mut servers: Vec<String> = Vec::new();
    for a in adapters {
        // Skip disconnected adapters: Windows reports placeholder DNS
        // servers (fec0::/10) for them.
        if a.status.eq_ignore_ascii_case("Disconnected") || a.status.eq_ignore_ascii_case("Down") {
            continue;
        }
        for dns in &a.dns_servers {
            // Windows reports fec0::/10 placeholders for adapters with no
            // real DNS server configured; don't present those as servers.
            if dns.to_lowercase().starts_with("fec0:") {
                continue;
            }
            if !servers.contains(dns) {
                servers.push(dns.clone());
            }
        }
    }
    if servers.is_empty() {
        NetworkCheck {
            id: "dns-servers".into(),
            title: "DNS servers configured".into(),
            detail: "No DNS servers were reported for any adapter.".into(),
            status: CheckStatus::NotReported,
        }
    } else {
        NetworkCheck {
            id: "dns-servers".into(),
            title: "DNS servers configured".into(),
            detail: format!("Configured: {}", servers.join(", ")),
            status: CheckStatus::Ok,
        }
    }
}

/// Ping `host` and return (average ms, replies received).
fn ping_avg_ms(host: &str, count: u32) -> Result<(f64, usize), String> {
    #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
    {
        return Err("ping is not available on this platform".to_string());
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
    let output: std::process::Output = unreachable!();
    #[cfg(target_os = "windows")]
    let output = run_output("ping", &["-n", &count.to_string(), "-w", "1000", host])?;
    #[cfg(target_os = "linux")]
    let output = run_output("ping", &["-c", &count.to_string(), "-W", "1", host])?;
    #[cfg(target_os = "macos")]
    let output = run_output("ping", &["-c", &count.to_string(), "-W", "1000", host])?;
    let text = String::from_utf8_lossy(&output.stdout).to_string();
    let times = ping_reply_times(&text);
    if times.is_empty() {
        return Err("no replies".to_string());
    }
    let avg = times.iter().sum::<f64>() / times.len() as f64;
    Ok((avg, times.len()))
}

/// Extract per-reply times (ms) from ping output in English locales:
/// "time=12ms", "time<1ms", "time=0.412 ms". Locale variants using the
/// same `time` token are covered; output without replies yields empty.
fn ping_reply_times(text: &str) -> Vec<f64> {
    let lower = text.to_lowercase();
    let mut out = Vec::new();
    let mut search_from = 0;
    while let Some(rel) = lower[search_from..].find("time") {
        let pos = search_from + rel + 4;
        let rest = lower[pos..].trim_start();
        // Require `time=` or `time<` so words like "timed out" don't match.
        if rest.starts_with('=') || rest.starts_with('<') {
            let number: String = rest[1..]
                .trim_start()
                .chars()
                .take_while(|c| c.is_ascii_digit() || *c == '.')
                .collect();
            if let Ok(ms) = number.parse::<f64>() {
                out.push(ms);
            }
        }
        search_from = pos;
        if search_from >= lower.len() {
            break;
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Adapter inventory
// ---------------------------------------------------------------------------

fn adapters() -> Vec<NetworkAdapter> {
    #[cfg(target_os = "windows")]
    {
        windows_adapters()
    }
    #[cfg(target_os = "linux")]
    {
        linux_adapters()
    }
    #[cfg(target_os = "macos")]
    {
        macos_adapters()
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
    {
        Vec::new()
    }
}

#[cfg(target_os = "windows")]
const ADAPTER_SCRIPT: &str = r#"
Get-NetIPConfiguration | ForEach-Object {
    [pscustomobject]@{
        Alias = [string]$_.InterfaceAlias
        IPv4 = [string]($_.IPv4Address.IPAddress -join ',')
        Gateway = [string]($_.IPv4DefaultGateway.NextHop -join ',')
        Dns = [string]($_.DNSServer.ServerAddresses -join ',')
        Mac = [string]$_.NetAdapter.MacAddress
        Status = [string]$_.NetAdapter.Status
    }
} | ConvertTo-Json -Compress
"#;

#[cfg(target_os = "windows")]
fn windows_adapters() -> Vec<NetworkAdapter> {
    let Ok(output) = run_output(
        "powershell",
        &[
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            ADAPTER_SCRIPT,
        ],
    ) else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    parse_windows_adapters_json(&stdout)
}

#[cfg(target_os = "windows")]
fn parse_windows_adapters_json(stdout: &str) -> Vec<NetworkAdapter> {
    let Some(start) = stdout.find(|c| c == '[' || c == '{') else {
        return Vec::new();
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&stdout[start..]) else {
        return Vec::new();
    };
    let items: Vec<serde_json::Value> = match value {
        serde_json::Value::Array(arr) => arr,
        single @ serde_json::Value::Object(_) => vec![single],
        _ => Vec::new(),
    };
    items
        .iter()
        .map(|item| {
            let get = |k: &str| {
                item.get(k)
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string()
            };
            NetworkAdapter {
                name: get("Alias"),
                ipv4: first_of_csv(&get("IPv4")),
                gateway: first_of_csv(&get("Gateway")),
                dns_servers: split_csv(&get("Dns")),
                mac: get("Mac"),
                status: get("Status"),
            }
        })
        .filter(|a| !a.name.is_empty())
        .collect()
}

#[cfg(target_os = "windows")]
fn split_csv(s: &str) -> Vec<String> {
    s.split(',').map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).collect()
}

#[cfg(target_os = "windows")]
fn first_of_csv(s: &str) -> String {
    split_csv(s).into_iter().next().unwrap_or_default()
}

#[cfg(target_os = "linux")]
fn linux_adapters() -> Vec<NetworkAdapter> {
    let gateway = linux_default_gateway();
    let dns_servers = linux_dns_servers();
    let mut out = Vec::new();
    let Ok(read) = std::fs::read_dir("/sys/class/net") else {
        return out;
    };
    for entry in read.flatten() {
        let dir = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if name == "lo" {
            continue;
        }
        let read_trim = |file: &str| {
            std::fs::read_to_string(dir.join(file))
                .map(|s| s.trim().to_string())
                .unwrap_or_default()
        };
        let operstate = read_trim("operstate");
        // /proc/net/fib_trie is complex; IPv4 per device via hostname -I
        // is global only. Use `ip -o -4 addr show <dev>` when present,
        // else leave unreported rather than guessing.
        let ipv4 = linux_ipv4_for(&name);
        out.push(NetworkAdapter {
            name,
            ipv4,
            gateway: gateway.clone(),
            dns_servers: dns_servers.clone(),
            mac: read_trim("address"),
            status: operstate,
        });
    }
    out
}

#[cfg(target_os = "linux")]
fn linux_ipv4_for(device: &str) -> String {
    let Ok(output) = run_output("ip", &["-o", "-4", "addr", "show", device]) else {
        return String::new();
    };
    let text = String::from_utf8_lossy(&output.stdout);
    for token in text.split_whitespace() {
        if token.contains('.') && token.chars().all(|c| c.is_ascii_digit() || c == '.' || c == '/') {
            return token.split('/').next().unwrap_or(token).to_string();
        }
    }
    String::new()
}

#[cfg(any(target_os = "linux", test))]
fn parse_default_gateway_route(content: &str) -> Option<String> {
    // /proc/net/route columns: Iface Destination Gateway Flags ... (hex).
    for line in content.lines().skip(1) {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() >= 3 && cols[1] == "00000000" && cols[2] != "00000000" {
            return ipv4_from_little_endian_hex(cols[2]);
        }
    }
    None
}

#[cfg(any(target_os = "linux", test))]
fn ipv4_from_little_endian_hex(hex: &str) -> Option<String> {
    let value = u32::from_str_radix(hex, 16).ok()?;
    Some(format!(
        "{}.{}.{}.{}",
        value & 0xff,
        (value >> 8) & 0xff,
        (value >> 16) & 0xff,
        (value >> 24) & 0xff
    ))
}

#[cfg(target_os = "linux")]
fn linux_default_gateway() -> String {
    let content = std::fs::read_to_string("/proc/net/route").unwrap_or_default();
    parse_default_gateway_route(&content).unwrap_or_default()
}

#[cfg(target_os = "linux")]
fn linux_dns_servers() -> Vec<String> {
    let content = std::fs::read_to_string("/etc/resolv.conf").unwrap_or_default();
    content
        .lines()
        .filter_map(|l| l.trim().strip_prefix("nameserver"))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

#[cfg(target_os = "macos")]
fn macos_adapters() -> Vec<NetworkAdapter> {
    let gateway = macos_default_gateway();
    let dns_servers = macos_dns_servers();
    let ifconfig = run_output("ifconfig", &[]).map_or_else(
        |_| String::new(),
        |o| String::from_utf8_lossy(&o.stdout).to_string(),
    );
    parse_ifconfig(&ifconfig, &gateway, &dns_servers)
}

#[cfg(any(target_os = "macos", test))]
fn parse_ifconfig(
    text: &str,
    gateway: &str,
    dns_servers: &[String],
) -> Vec<NetworkAdapter> {
    let mut out: Vec<NetworkAdapter> = Vec::new();
    let mut current: Option<NetworkAdapter> = None;
    for line in text.lines() {
        let is_header = !line.starts_with(|c: char| c.is_whitespace()) && line.contains(':');
        if is_header {
            if let Some(a) = current.take() {
                if !a.ipv4.is_empty() {
                    out.push(a);
                }
            }
            let name = line.split(':').next().unwrap_or("").trim().to_string();
            current = Some(NetworkAdapter {
                name,
                gateway: gateway.to_string(),
                dns_servers: dns_servers.to_vec(),
                ..Default::default()
            });
            continue;
        }
        let Some(a) = current.as_mut() else {
            continue;
        };
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("ether ") {
            a.mac = rest.split_whitespace().next().unwrap_or("").to_string();
        } else if let Some(rest) = trimmed.strip_prefix("inet ") {
            // "inet 192.168.1.5 netmask 0xffffff00 broadcast ..."
            if a.ipv4.is_empty() {
                a.ipv4 = rest.split_whitespace().next().unwrap_or("").to_string();
            }
        } else if let Some(rest) = trimmed.strip_prefix("status:") {
            a.status = rest.trim().to_string();
        }
    }
    if let Some(a) = current.take() {
        if !a.ipv4.is_empty() {
            out.push(a);
        }
    }
    out
}

#[cfg(target_os = "macos")]
fn macos_default_gateway() -> String {
    let Ok(output) = run_output("route", &["-n", "get", "default"]) else {
        return String::new();
    };
    let text = String::from_utf8_lossy(&output.stdout);
    parse_route_gateway(&text).unwrap_or_default()
}

#[cfg(any(target_os = "macos", test))]
fn parse_route_gateway(text: &str) -> Option<String> {
    for line in text.lines() {
        if let Some(rest) = line.trim().strip_prefix("gateway:") {
            let gw = rest.trim().split_whitespace().next().unwrap_or("");
            if !gw.is_empty() {
                return Some(gw.to_string());
            }
        }
    }
    None
}

#[cfg(target_os = "macos")]
fn macos_dns_servers() -> Vec<String> {
    let Ok(output) = run_output("scutil", &["--dns"]) else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&output.stdout);
    parse_scutil_dns(&text)
}

#[cfg(any(target_os = "macos", test))]
fn parse_scutil_dns(text: &str) -> Vec<String> {
    // Only the first resolver section (the primary one).
    let mut out: Vec<String> = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("resolver #") && !out.is_empty() {
            break;
        }
        if let Some(rest) = trimmed.strip_prefix("nameserver[") {
            // "nameserver[0] : 192.168.1.1"
            if let Some((_, value)) = rest.split_once(':') {
                let ip = value.trim().to_string();
                if !ip.is_empty() && !out.contains(&ip) {
                    out.push(ip);
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ping_times_are_extracted() {
        let sample = "Reply from 10.0.0.1: bytes=32 time=12ms TTL=64\nReply from 10.0.0.1: bytes=32 time<1ms TTL=64\nRequest timed out.\nReply from 10.0.0.1: bytes=32 time=0.412 ms TTL=64\n";
        assert_eq!(ping_reply_times(sample), vec![12.0, 1.0, 0.412]);
        assert!(ping_reply_times("Request timed out.").is_empty());
    }

    #[test]
    fn route_gateway_hex_is_little_endian() {
        // 0101A8C0 little-endian -> 192.168.1.1
        assert_eq!(
            ipv4_from_little_endian_hex("0101A8C0"),
            Some("192.168.1.1".to_string())
        );
        let route = "Iface\tDestination\tGateway\tFlags\neth0\t00000000\t0101A8C0\t0003\n";
        assert_eq!(parse_default_gateway_route(route), Some("192.168.1.1".to_string()));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_adapters_json_parses() {
        let json = "[{\"Alias\":\"Ethernet\",\"IPv4\":\"192.168.1.5\",\"Gateway\":\"192.168.1.1\",\"Dns\":\"192.168.1.1,8.8.8.8\",\"Mac\":\"AA:BB:CC:DD:EE:FF\",\"Status\":\"Up\"},{\"Alias\":\"Wi-Fi\",\"IPv4\":\"\",\"Gateway\":\"\",\"Dns\":\"\",\"Mac\":\"\",\"Status\":\"Down\"}]";
        let adapters = parse_windows_adapters_json(json);
        assert_eq!(adapters.len(), 2);
        assert_eq!(adapters[0].ipv4, "192.168.1.5");
        assert_eq!(adapters[0].dns_servers, vec!["192.168.1.1", "8.8.8.8"]);
    }

    #[test]
    fn ifconfig_and_route_parsing() {
        let gw = parse_route_gateway("   gateway: 192.168.1.1\n").expect("gateway");
        assert_eq!(gw, "192.168.1.1");
        let dns = vec!["192.168.1.1".to_string()];
        let text = "en0: flags=8863<UP> mtu 1500\n\tether aa:bb:cc:dd:ee:ff\n\tinet 192.168.1.5 netmask 0xffffff00\n\tstatus: active\nlo0: flags=8049<UP> mtu 16384\n\tinet 127.0.0.1 netmask 0xff000000\n";
        let adapters = parse_ifconfig(text, &gw, &dns);
        // lo0 has inet in this sample too, so both appear; en0 first.
        assert_eq!(adapters[0].name, "en0");
        assert_eq!(adapters[0].ipv4, "192.168.1.5");
        assert_eq!(adapters[0].mac, "aa:bb:cc:dd:ee:ff");
        assert_eq!(adapters[0].status, "active");
    }

    #[test]
    fn scutil_dns_first_resolver_only() {
        let text = "resolver #1\n  nameserver[0] : 192.168.1.1\n  nameserver[1] : 8.8.8.8\n\nresolver #2\n  nameserver[0] : 10.0.0.1\n";
        assert_eq!(parse_scutil_dns(text), vec!["192.168.1.1", "8.8.8.8"]);
    }

    #[cfg(target_os = "windows")]
    #[test]
    #[ignore = "live diagnostics on this machine (network probes)"]
    fn live_diagnostics() {
        let report = run_diagnostics();
        println!("adapters: {:?}", report.adapters);
        for check in &report.checks {
            println!("{} [{}] {}", check.title, check.status.title(), check.detail);
        }
        assert!(!report.adapters.is_empty());
    }
}
