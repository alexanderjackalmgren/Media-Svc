//! Open inbound LAN access for the website port and mDNS discovery.

use std::{
    path::Path,
    process::Command,
};

#[cfg(windows)]
use std::path::PathBuf;

use tracing::{info, warn};

#[cfg(windows)]
const RULE: &str = "Media-Svc";
#[cfg(windows)]
const DISCOVERY_RULE: &str = "Media-Svc discovery";
#[cfg(windows)]
const MDNS_PORT: u16 = 5353;

pub fn ensure_lan_access(port: u16) {
    if running_in_docker() {
        return;
    }
    match ensure_open(port) {
        Ok(()) => info!(port, "LAN firewall access is ready"),
        Err(error) => warn!(%error, "LAN firewall access could not be opened"),
    }
}

pub fn open_lan_access(port: u16) -> Result<(), String> {
    if lan_access_ready(port)? {
        return Ok(());
    }
    add_rules(port)
}

fn ensure_open(port: u16) -> Result<(), String> {
    match open_lan_access(port) {
        Ok(()) => Ok(()),
        Err(error) if needs_elevation(&error) => {
            request_elevation(port)?;
            if lan_access_ready(port)? {
                Ok(())
            } else {
                Err("Windows still blocks other devices from reaching Media-Svc.".into())
            }
        }
        Err(error) => Err(error),
    }
}

fn lan_access_ready(port: u16) -> Result<bool, String> {
    #[cfg(windows)]
    {
        windows_ready(port)
    }
    #[cfg(target_os = "linux")]
    {
        linux_ready(port)
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = port;
        Ok(true)
    }
}

fn add_rules(port: u16) -> Result<(), String> {
    #[cfg(windows)]
    {
        windows_add(port)
    }
    #[cfg(target_os = "linux")]
    {
        linux_add(port)
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = port;
        Ok(())
    }
}

fn needs_elevation(error: &str) -> bool {
    cfg!(windows) && error.contains("elevation")
}

fn request_elevation(port: u16) -> Result<(), String> {
    #[cfg(windows)]
    {
        let exe = program_path()?;
        let script = format!(
            "Start-Process -FilePath '{}' -ArgumentList '--allow-lan-firewall','{port}' -Verb RunAs -Wait",
            exe.display().to_string().replace('\'', "''")
        );
        let status = Command::new("powershell")
            .args(["-NoProfile", "-Command", &script])
            .status()
            .map_err(|e| format!("cannot ask Windows to allow Media-Svc: {e}"))?;
        if status.success() {
            Ok(())
        } else {
            Err("Windows did not allow Media-Svc through the firewall.".into())
        }
    }
    #[cfg(not(windows))]
    {
        let _ = port;
        Err("administrator access is required to open the firewall".into())
    }
}

#[cfg(windows)]
fn program_path() -> Result<PathBuf, String> {
    std::env::current_exe().map_err(|e| format!("cannot find the Media-Svc program: {e}"))
}

fn running_in_docker() -> bool {
    Path::new("/.dockerenv").exists()
}

#[cfg(windows)]
fn windows_ready(port: u16) -> Result<bool, String> {
    let exe = program_path()?;
    let named = rule_allows(RULE, &exe, "TCP", port)? && rule_allows(DISCOVERY_RULE, &exe, "UDP", MDNS_PORT)?;
    Ok(named || program_allowed(&exe)?)
}

#[cfg(windows)]
fn windows_add(port: u16) -> Result<(), String> {
    let exe = program_path()?;
    for name in [RULE, DISCOVERY_RULE] {
        let _ = Command::new("netsh")
            .args(["advfirewall", "firewall", "delete", "rule", &format!("name={name}")])
            .output();
    }
    add_windows_rule(RULE, &exe, "TCP", port)?;
    add_windows_rule(DISCOVERY_RULE, &exe, "UDP", MDNS_PORT)?;
    if windows_ready(port)? {
        Ok(())
    } else {
        Err("firewall rules were not saved".into())
    }
}

#[cfg(windows)]
fn add_windows_rule(name: &str, exe: &Path, protocol: &str, port: u16) -> Result<(), String> {
    let output = Command::new("netsh")
        .args([
            "advfirewall",
            "firewall",
            "add",
            "rule",
            &format!("name={name}"),
            "dir=in",
            "action=allow",
            &format!("program={}", exe.display()),
            &format!("protocol={protocol}"),
            &format!("localport={port}"),
            "profile=private,public",
            "enable=yes",
        ])
        .output()
        .map_err(|e| format!("cannot update the Windows firewall: {e}"))?;
    if output.status.success() {
        Ok(())
    } else {
        let text = String::from_utf8_lossy(&output.stderr);
        let text = if text.trim().is_empty() {
            String::from_utf8_lossy(&output.stdout)
        } else {
            text
        };
        if text.to_ascii_lowercase().contains("requires elevation") {
            Err("elevation".into())
        } else {
            Err(text.trim().to_string())
        }
    }
}

#[cfg(windows)]
fn rule_allows(name: &str, exe: &Path, protocol: &str, port: u16) -> Result<bool, String> {
    let output = Command::new("netsh")
        .args(["advfirewall", "firewall", "show", "rule", &format!("name={name}"), "verbose"])
        .output()
        .map_err(|e| format!("cannot read the Windows firewall: {e}"))?;
    let text = String::from_utf8_lossy(&output.stdout);
    if !output.status.success() || text.contains("No rules match") {
        return Ok(false);
    }
    Ok(rule_blocks(&text).into_iter().any(|rule| {
        rule.enabled
            && rule.allow
            && rule.inbound
            && rule.protocol.eq_ignore_ascii_case(protocol)
            && rule.port == port.to_string()
            && same_program(&rule.program, exe)
            && rule.private
            && rule.public
    }))
}

#[cfg(windows)]
fn program_allowed(exe: &Path) -> Result<bool, String> {
    let name = exe
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| "cannot read the Media-Svc program name".to_string())?;
    let output = Command::new("netsh")
        .args(["advfirewall", "firewall", "show", "rule", &format!("name={name}"), "verbose"])
        .output()
        .map_err(|e| format!("cannot read the Windows firewall: {e}"))?;
    let text = String::from_utf8_lossy(&output.stdout);
    if !output.status.success() || text.contains("No rules match") {
        return Ok(false);
    }
    let rules = rule_blocks(&text);
    let tcp = rules.iter().any(|rule| {
        rule.enabled && rule.allow && rule.inbound && rule.protocol.eq_ignore_ascii_case("TCP") && same_program(&rule.program, exe)
    });
    let udp = rules.iter().any(|rule| {
        rule.enabled && rule.allow && rule.inbound && rule.protocol.eq_ignore_ascii_case("UDP") && same_program(&rule.program, exe)
    });
    Ok(tcp && udp)
}

#[cfg(windows)]
struct FirewallRule {
    enabled: bool,
    allow: bool,
    inbound: bool,
    private: bool,
    public: bool,
    protocol: String,
    port: String,
    program: String,
}

#[cfg(windows)]
fn rule_blocks(text: &str) -> Vec<FirewallRule> {
    let mut rules = Vec::new();
    let mut current = FirewallRule {
        enabled: false,
        allow: false,
        inbound: false,
        private: false,
        public: false,
        protocol: String::new(),
        port: String::new(),
        program: String::new(),
    };
    let mut started = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with("Rule Name:") {
            if started {
                rules.push(current);
            }
            started = true;
            current = FirewallRule {
                enabled: false,
                allow: false,
                inbound: false,
                private: false,
                public: false,
                protocol: String::new(),
                port: String::new(),
                program: String::new(),
            };
            continue;
        }
        let Some((key, value)) = line.split_once(':') else { continue };
        let value = value.trim();
        match key.trim() {
            "Enabled" => current.enabled = value.eq_ignore_ascii_case("Yes"),
            "Direction" => current.inbound = value.eq_ignore_ascii_case("In"),
            "Action" => current.allow = value.eq_ignore_ascii_case("Allow"),
            "Profiles" => {
                let profiles = value.to_ascii_lowercase();
                current.private = profiles.contains("private") || profiles.contains("any");
                current.public = profiles.contains("public") || profiles.contains("any");
            }
            "Protocol" => current.protocol = value.to_string(),
            "LocalPort" => current.port = value.to_string(),
            "Program" => current.program = value.to_string(),
            _ => {}
        }
    }
    if started {
        rules.push(current);
    }
    rules
}

#[cfg(windows)]
fn same_program(rule_program: &str, exe: &Path) -> bool {
    let left = rule_program.replace('/', "\\").to_ascii_lowercase();
    let right = exe.display().to_string().replace('/', "\\").to_ascii_lowercase();
    left == right
}

#[cfg(target_os = "linux")]
fn linux_ready(port: u16) -> Result<bool, String> {
    if ufw_active() {
        let text = command_text("ufw", &["status"])?;
        return Ok(text.contains(&format!("{port}/tcp")) && text.contains("5353/udp"));
    }
    if firewalld_active() {
        let tcp = command_ok("firewall-cmd", &["--query-port", &format!("{port}/tcp")]);
        let udp = command_ok("firewall-cmd", &["--query-port", "5353/udp"]);
        return Ok(tcp && udp);
    }
    Ok(true)
}

#[cfg(target_os = "linux")]
fn linux_add(port: u16) -> Result<(), String> {
    if ufw_active() {
        run_checked("ufw", &["allow", &format!("{port}/tcp")])?;
        run_checked("ufw", &["allow", "5353/udp"])?;
        return Ok(());
    }
    if firewalld_active() {
        run_checked("firewall-cmd", &["--add-port", &format!("{port}/tcp")])?;
        run_checked("firewall-cmd", &["--add-port", "5353/udp"])?;
        run_checked("firewall-cmd", &["--permanent", "--add-port", &format!("{port}/tcp")])?;
        run_checked("firewall-cmd", &["--permanent", "--add-port", "5353/udp"])?;
        return Ok(());
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn ufw_active() -> bool {
    command_text("ufw", &["status"]).is_ok_and(|text| text.lines().any(|line| line.trim() == "Status: active"))
}

#[cfg(target_os = "linux")]
fn firewalld_active() -> bool {
    command_ok("firewall-cmd", &["--state"])
}

#[cfg(target_os = "linux")]
fn command_text(program: &str, args: &[&str]) -> Result<String, String> {
    let output = Command::new(program)
        .args(args)
        .output()
        .map_err(|e| format!("cannot run {program}: {e}"))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
    }
}

#[cfg(target_os = "linux")]
fn command_ok(program: &str, args: &[&str]) -> bool {
    Command::new(program).args(args).output().is_ok_and(|output| output.status.success())
}

#[cfg(target_os = "linux")]
fn run_checked(program: &str, args: &[&str]) -> Result<(), String> {
    command_text(program, args).map(|_| ())
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn reads_windows_firewall_rule_blocks() {
        let text = "\
Rule Name: Media-Svc\n\
Enabled: Yes\n\
Direction: In\n\
Profiles: Private,Public\n\
Protocol: TCP\n\
LocalPort: 8080\n\
Program: C:\\Media\\media-svc.exe\n\
Action: Allow\n";
        let rules = rule_blocks(text);
        assert_eq!(rules.len(), 1);
        assert!(rules[0].enabled && rules[0].allow && rules[0].inbound && rules[0].public);
        assert_eq!(rules[0].port, "8080");
        assert!(same_program(&rules[0].program, Path::new(r"C:\Media\media-svc.exe")));
    }
}
