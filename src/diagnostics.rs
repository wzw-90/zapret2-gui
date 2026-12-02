use crate::cmd_utils::silent_command;
use std::time::Instant;

#[derive(Debug, Clone)]
pub struct DiagnosticReport {
    pub is_admin: bool,
    pub os_name: String,
    pub architecture: String,
    pub is_arm64: bool,
    pub is_win7_or_8: bool,
    pub win7_sha2_ok: Option<bool>,
    pub hvci_active: bool,
    pub lso_enabled: bool,
    pub active_adapters: Vec<String>,
    pub windivert_driver_present: bool,
    pub conflicting_software: Vec<String>,
    pub system_proxy_active: bool,
    pub system_proxy_server: Option<String>,
    pub youtube_status: String,
    pub youtube_latency_ms: Option<u128>,
    pub discord_status: String,
    pub discord_latency_ms: Option<u128>,
}

pub struct Diagnostics;

impl Diagnostics {
    pub fn is_admin() -> bool {
        #[cfg(target_os = "windows")]
        {
            if let Ok(output) = silent_command("net").arg("session").output() {
                output.status.success()
            } else {
                false
            }
        }
        #[cfg(not(target_os = "windows"))]
        true
    }

    pub fn detect_os_and_arch() -> (String, String, bool, bool, Option<bool>) {
        let arch = std::env::var("PROCESSOR_ARCHITEW6432")
            .or_else(|_| std::env::var("PROCESSOR_ARCHITECTURE"))
            .unwrap_or_else(|_| "x64".to_string());
        let is_arm64 = arch.to_uppercase().contains("ARM64");

        let mut os_name = "Windows".to_string();
        let mut is_win7_or_8 = false;
        let mut win7_sha2_ok = None;

        // Получаем информацию об ОС через реестр Windows бесшумно
        let ps_script = "(Get-ItemProperty 'HKLM:\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion').ProductName + ' ' + (Get-ItemProperty 'HKLM:\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion').DisplayVersion";
        if let Ok(output) = silent_command("powershell")
            .args(["-NoProfile", "-Command", ps_script])
            .output()
        {
            let raw = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if !raw.is_empty() {
                os_name = raw;
            }
        }

        // Проверяем версию ядра
        let ver_script = "[System.Environment]::OSVersion.Version.Major.ToString() + '.' + [System.Environment]::OSVersion.Version.Minor.ToString()";
        if let Ok(output) = silent_command("powershell")
            .args(["-NoProfile", "-Command", ver_script])
            .output()
        {
            let ver = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if ver.starts_with("6.") {
                is_win7_or_8 = true;
                // Проверяем наличие KB4474419 для SHA-256
                let kb_check = "if (Get-HotFix -Id 'KB4474419' -ErrorAction SilentlyContinue) { 'INSTALLED' } else { 'MISSING' }";
                if let Ok(kb_out) = silent_command("powershell")
                    .args(["-NoProfile", "-Command", kb_check])
                    .output()
                {
                    let kb_str = String::from_utf8_lossy(&kb_out.stdout);
                    win7_sha2_ok = Some(kb_str.contains("INSTALLED"));
                }
            }
        }

        (os_name, arch, is_arm64, is_win7_or_8, win7_sha2_ok)
    }

    pub fn check_hvci() -> bool {
        let ps_cmd = "(Get-CimInstance -ClassName Win32_DeviceGuard -Namespace root\\Microsoft\\Windows\\DeviceGuard -ErrorAction SilentlyContinue).SecurityServicesRunning -contains 2";
        if let Ok(output) = silent_command("powershell")
            .args(["-NoProfile", "-Command", ps_cmd])
            .output()
        {
            String::from_utf8_lossy(&output.stdout).to_lowercase().contains("true")
        } else {
            false
        }
    }

    pub fn check_lso_and_adapters() -> (bool, Vec<String>) {
        let mut lso_enabled = false;
        let mut adapters = Vec::new();

        // Проверка LSO
        let lso_cmd = "(Get-NetAdapterLso -ErrorAction SilentlyContinue | Where-Object { $_.IPv4Enabled -eq $true -or $_.IPv6Enabled -eq $true }).Count -gt 0";
        if let Ok(output) = silent_command("powershell")
            .args(["-NoProfile", "-Command", lso_cmd])
            .output()
        {
            lso_enabled = String::from_utf8_lossy(&output.stdout).to_lowercase().contains("true");
        }

        // Список активных адаптеров
        let adapt_cmd = "Get-NetAdapter -ErrorAction SilentlyContinue | Where-Object { $_.Status -eq 'Up' } | ForEach-Object { $_.Name + ' (' + $_.InterfaceDescription + ')' }";
        if let Ok(output) = silent_command("powershell")
            .args(["-NoProfile", "-Command", adapt_cmd])
            .output()
        {
            for line in String::from_utf8_lossy(&output.stdout).lines() {
                let trimmed = line.trim();
                if !trimmed.is_empty() {
                    adapters.push(trimmed.to_string());
                }
            }
        }

        (lso_enabled, adapters)
    }

    pub fn optimize_adapters() -> Result<String, String> {
        let ps_cmd = "Disable-NetAdapterLso -Name * -IPv4 -IPv6 -ErrorAction SilentlyContinue; netsh int tcp set global timestamps=enabled | Out-Null; netsh int tcp set global autotuninglevel=normal | Out-Null";
        let output = silent_command("powershell")
            .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", ps_cmd])
            .output()
            .map_err(|e| e.to_string())?;

        if output.status.success() {
            Ok("LSO успешно отключен, стек TCP/IP оптимизирован!".to_string())
        } else {
            Err(String::from_utf8_lossy(&output.stderr).to_string())
        }
    }

    pub fn fix_dns() -> Result<String, String> {
        #[cfg(target_os = "windows")]
        {
            // Шаг 1: Регистрируем DoH (DNS over HTTPS) шаблоны для Cloudflare и Google
            // Это позволяет Windows автоматически шифровать DNS-запросы, обходя перехват провайдером
            let doh_cmds = [
                "netsh dns add encryption server=1.1.1.1 dohtemplate=https://cloudflare-dns.com/dns-query autoupgrade=yes udpfallback=no",
                "netsh dns add encryption server=8.8.8.8 dohtemplate=https://dns.google/dns-query autoupgrade=yes udpfallback=no",
                "netsh dns add encryption server=1.0.0.1 dohtemplate=https://cloudflare-dns.com/dns-query autoupgrade=yes udpfallback=no",
                "netsh dns add encryption server=8.8.4.4 dohtemplate=https://dns.google/dns-query autoupgrade=yes udpfallback=no",
            ];
            for cmd in &doh_cmds {
                let _ = silent_command("cmd")
                    .args(["/c", cmd])
                    .output();
            }

            // Шаг 2: Устанавливаем DNS-серверы и отключаем IPv6 на физических адаптерах
            let ps_cmd = "Get-NetAdapter | Where-Object { $_.Status -eq 'Up' -and $_.InterfaceDescription -notmatch 'Virtual|Loopback|TAP|TUN|Happ' } | ForEach-Object { Set-DnsClientServerAddress -InterfaceIndex $_.InterfaceIndex -ServerAddresses ('1.1.1.1', '8.8.8.8') -ErrorAction SilentlyContinue; Disable-NetAdapterBinding -Name $_.Name -ComponentID ms_tcpip6 -ErrorAction SilentlyContinue }; Clear-DnsClientCache";
            let output = silent_command("powershell")
                .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", ps_cmd])
                .output()
                .map_err(|e| e.to_string())?;

            if output.status.success() {
                Ok("DNS over HTTPS (DoH) включён! DNS 1.1.1.1 + 8.8.8.8 установлены, IPv6 отключён, кэш очищен.".to_string())
            } else {
                Err(String::from_utf8_lossy(&output.stderr).to_string())
            }
        }
        #[cfg(not(target_os = "windows"))]
        Ok("Не требуется".to_string())
    }

    pub fn check_conflicts() -> Vec<String> {
        let mut conflicts = Vec::new();
        let suspicious_services = [
            ("Killer Network Service", "KNDBFR"),
            ("CFosSpeed Traffic Shaper", "cfosspeed"),
            ("ASUS ROG GameFirst", "GameFirst"),
            ("SmartByte Network Service", "SmartByte"),
        ];

        for (name, service_name) in suspicious_services {
            if let Ok(output) = silent_command("sc").args(["query", service_name]).output() {
                let s = String::from_utf8_lossy(&output.stdout);
                if s.contains("RUNNING") || s.contains("STOPPED") {
                    conflicts.push(name.to_string());
                }
            }
        }

        // Проверяем запущенные VPN / Прокси клиенты, которые могут перехватывать сетевой трафик
        let suspicious_processes = [
            ("Xray Core / V2Ray", "xray"),
            ("Happ Proxy (TUN/VPN)", "happ"),
            ("Sing-Box Core", "sing-box"),
            ("NekoRay / NekoBox", "nekoray"),
            ("Clash VPN/Proxy", "clash"),
        ];

        if let Ok(output) = silent_command("tasklist").output() {
            let s = String::from_utf8_lossy(&output.stdout).to_lowercase();
            for (display, proc_name) in suspicious_processes {
                if s.contains(proc_name) {
                    conflicts.push(format!("{} (активен)", display));
                }
            }
        }

        conflicts
    }

    pub fn check_windivert_files() -> bool {
        let base = crate::assets::resolve_working_directory();
        let dll = base.join("bin").join("WinDivert.dll");
        let sys = base.join("bin").join("WinDivert64.sys");
        dll.exists() && sys.exists()
    }

    pub fn add_defender_exclusion() -> Result<(), String> {
        let dir = crate::assets::resolve_working_directory();
        let path_str = dir.to_string_lossy().to_string();

        let ps_cmd = format!(
            "Add-MpPreference -ExclusionPath '{}'; Add-MpPreference -ExclusionProcess 'winws2.exe'",
            path_str
        );

        let output = silent_command("powershell")
            .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &ps_cmd])
            .output()
            .map_err(|e| e.to_string())?;

        if output.status.success() {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&output.stderr).to_string())
        }
    }

    pub fn run_full_report(is_bypass_active: bool) -> DiagnosticReport {
        let is_admin = Self::is_admin();
        let (os_name, architecture, is_arm64, is_win7_or_8, win7_sha2_ok) = Self::detect_os_and_arch();
        let hvci_active = Self::check_hvci();
        let (lso_enabled, active_adapters) = Self::check_lso_and_adapters();
        let windivert_driver_present = Self::check_windivert_files();
        let conflicting_software = Self::check_conflicts();
        let (system_proxy_active, system_proxy_server) = Self::check_system_proxy();

        // Тест доступности YouTube
        let (youtube_status, youtube_latency_ms) = Self::test_http("https://www.youtube.com", is_bypass_active);

        // Тест доступности Discord
        let (discord_status, discord_latency_ms) = Self::test_http("https://discord.com", is_bypass_active);

        DiagnosticReport {
            is_admin,
            os_name,
            architecture,
            is_arm64,
            is_win7_or_8,
            win7_sha2_ok,
            hvci_active,
            lso_enabled,
            active_adapters,
            windivert_driver_present,
            conflicting_software,
            system_proxy_active,
            system_proxy_server,
            youtube_status,
            youtube_latency_ms,
            discord_status,
            discord_latency_ms,
        }
    }

    pub fn check_system_proxy() -> (bool, Option<String>) {
        #[cfg(target_os = "windows")]
        {
            let ps_script = "Get-ItemProperty 'HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings' | ForEach-Object { '' + $_.ProxyEnable + '|' + $_.ProxyServer }";
            if let Ok(output) = silent_command("powershell")
                .args(["-NoProfile", "-Command", ps_script])
                .output()
            {
                let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
                if let Some((enable_str, server)) = text.split_once('|') {
                    let enabled = enable_str.trim() == "1";
                    let s = server.trim();
                    let s_opt = if !s.is_empty() { Some(s.to_string()) } else { None };
                    return (enabled, s_opt);
                }
            }
        }
        (false, None)
    }

    pub fn disable_system_proxy() -> Result<(), String> {
        #[cfg(target_os = "windows")]
        {
            let ps_script = "Set-ItemProperty 'HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings' -Name ProxyEnable -Value 0";
            let output = silent_command("powershell")
                .args(["-NoProfile", "-Command", ps_script])
                .output()
                .map_err(|e| e.to_string())?;
            if output.status.success() {
                Ok(())
            } else {
                Err(String::from_utf8_lossy(&output.stderr).to_string())
            }
        }
        #[cfg(not(target_os = "windows"))]
        Ok(())
    }

    fn test_http(url: &str, is_bypass_active: bool) -> (String, Option<u128>) {
        let start = Instant::now();
        let config = ureq::config::Config::builder()
            .timeout_global(Some(std::time::Duration::from_secs(7)))
            .build();
        let agent = ureq::Agent::new_with_config(config);

        match agent.get(url).call() {
            Ok(response) => {
                let ms = start.elapsed().as_millis();
                let status = format!("Доступен (HTTP {})", response.status().as_u16());
                (status, Some(ms))
            }
            Err(e) => {
                let ms = start.elapsed().as_millis();
                let err_str = e.to_string();
                if err_str.contains("11001") || err_str.contains("неизвестен") || err_str.contains("not found") {
                    // Системный DNS заблокирован провайдером — пробуем DoH fallback
                    if let Some(result) = Self::test_http_with_doh_fallback(url, is_bypass_active) {
                        return result;
                    }
                    // DoH тоже не помог
                    ("Сбой DNS (хост не найден — провайдер блокирует DNS, нажмите «Настроить DNS»)".to_string(), Some(ms))
                } else if err_str.contains("timeout") {
                    let status = if is_bypass_active {
                        "Таймаут при активном обходе (ТСПУ блокирует — попробуйте другой режим или перезапустите обход)".to_string()
                    } else {
                        "Блокировка ТСПУ (таймаут 7 сек — запустите обход на Главной)".to_string()
                    };
                    (status, Some(ms))
                } else {
                    (format!("Сбой: {}", err_str), Some(ms))
                }
            }
        }
    }

    /// Резолвим хост через Cloudflare DoH (DNS over HTTPS) и пробуем подключиться по IP
    fn test_http_with_doh_fallback(url: &str, is_bypass_active: bool) -> Option<(String, Option<u128>)> {
        // Простой парсинг хоста из URL без внешних зависимостей
        let after_scheme = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://"))?;
        let host = after_scheme.split('/').next().unwrap_or(after_scheme);
        let scheme = if url.starts_with("https") { "https" } else { "http" };
        // Запрос к Cloudflare DoH
        let doh_url = format!("https://1.1.1.1/dns-query?name={}&type=A", host);
        let config = ureq::config::Config::builder()
            .timeout_global(Some(std::time::Duration::from_secs(5)))
            .build();
        let doh_agent = ureq::Agent::new_with_config(config);

        let mut doh_resp = doh_agent.get(&doh_url)
            .header("Accept", "application/dns-json")
            .call()
            .ok()?;

        let body = doh_resp.body_mut().read_to_string().ok()?;

        // Простой парсинг JSON — ищем IP адрес в ответе
        let ip = Self::extract_ip_from_doh_response(&body)?;

        // Подменяем хост на IP и пробуем снова
        let ip_url = format!("{}://{}/", scheme, ip);

        let start = Instant::now();
        let test_config = ureq::config::Config::builder()
            .timeout_global(Some(std::time::Duration::from_secs(7)))
            .build();
        let test_agent = ureq::Agent::new_with_config(test_config);

        match test_agent.get(&ip_url)
            .header("Host", host)
            .call()
        {
            Ok(response) => {
                let ms = start.elapsed().as_millis();
                Some((format!("Доступен через DoH (HTTP {}) — DNS провайдера заблокирован!", response.status().as_u16()), Some(ms)))
            }
            Err(e2) => {
                let ms = start.elapsed().as_millis();
                let err2 = e2.to_string();
                if err2.contains("timeout") {
                    let status = if is_bypass_active {
                        "DNS через DoH ОК, но ТСПУ блокирует (попробуйте другой режим)".to_string()
                    } else {
                        "DNS через DoH ОК, но ТСПУ блокирует (запустите обход на Главной)".to_string()
                    };
                    Some((status, Some(ms)))
                } else {
                    // Какая-то другая ошибка через DoH — TLS mismatch и т.д., это нормально для IP-подключения
                    // Значит DoH работает, DNS провайдера заблокирован
                    Some(("DNS провайдера заблокирован (DoH резолвинг ОК — нажмите «Настроить DNS»)".to_string(), Some(ms)))
                }
            }
        }
    }

    /// Извлекаем первый IP из JSON-ответа DoH (формат Cloudflare dns-json)
    fn extract_ip_from_doh_response(json: &str) -> Option<String> {
        // Ищем паттерн "data":"<IP>" в ответе — простой парсинг без serde
        for part in json.split("\"data\":\"") {
            if let Some(end) = part.find('"') {
                let candidate = &part[..end];
                // Проверяем что это IPv4 адрес
                if candidate.split('.').count() == 4
                    && candidate.split('.').all(|s| s.parse::<u8>().is_ok())
                {
                    return Some(candidate.to_string());
                }
            }
        }
        None
    }
}
