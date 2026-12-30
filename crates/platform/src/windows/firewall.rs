//! Whether the firewall of Windows lets others in the network reach a program. It is only read here, and never changed.

use super::com::{Com, This, apart, good};
use crate::Gate;
use std::path::Path;
use windows_sys::core::{GUID, HRESULT};
use winreg::RegKey;
use winreg::enums::HKEY_LOCAL_MACHINE;

const POLICY: GUID = GUID::from_u128(0xe2b3c97f_6ae1_41ac_817a_f6f92166d7dd);
const I_POLICY: GUID = GUID::from_u128(0x98325047_c671_4174_8d81_defcd3f03186);
const RULES: &str = r"SYSTEM\CurrentControlSet\Services\SharedAccess\Parameters\FirewallPolicy";
/// The kinds of network: their number for Windows, their name in a rule, and the key with their settings.
const KINDS: [(i32, &str, &str); 3] =
    [(1, "Domain", "DomainProfile"), (2, "Private", "StandardProfile"), (4, "Public", "PublicProfile")];

/// What one rule says about somebody who wants to reach this program at this port, in a network of this kind.
/// None: it is about something else.
fn says(rule: &str, program: &str, port: u16, kind: &str) -> Option<bool> {
    let parts: Vec<(&str, &str)> = rule.split('|').filter_map(|p| p.split_once('=')).collect();
    let all = |name: &str| parts.iter().filter(|(n, _)| *n == name).map(|(_, v)| *v).collect::<Vec<_>>();
    let is = |name: &str, value: &str| all(name).iter().any(|v| v.eq_ignore_ascii_case(value));
    let none_or = |name: &str, fits: &dyn Fn(&str) -> bool| all(name).is_empty() || all(name).into_iter().any(fits);
    let of_port = |p: &str| match p.split_once('-') {
        Some((from, to)) => from.parse().is_ok_and(|f: u16| f <= port) && to.parse().is_ok_and(|t: u16| port <= t),
        None => p.parse() == Ok(port),
    };
    let about = is("Active", "TRUE")
        && is("Dir", "In")
        && none_or("Protocol", &|p| p == "6")
        && none_or("Profile", &|p| p.eq_ignore_ascii_case(kind))
        && none_or("LPort", &of_port)
        && none_or("App", &|a| a.to_lowercase() == program);
    // A rule for every program counts too, if it is about this port alone.
    let own = !all("App").is_empty() || !all("LPort").is_empty();
    (about && own && all("Svc").is_empty()).then(|| is("Action", "Allow"))
}

/// Which kinds of network this computer is in right now.
fn networks() -> Option<i32> {
    // SAFETY: `apart` has made COM ready. The eighth function of INetFwPolicy2 (netfw.h) writes one number.
    let ask = || unsafe {
        let (policy, mut kinds) = (Com::new(&POLICY, &I_POLICY)?, 0);
        good(policy.at::<unsafe extern "system" fn(This, *mut i32) -> HRESULT>(7)(policy.0, &mut kinds))?;
        Ok(kinds)
    };
    apart(ask).ok().filter(|k| *k != 0)
}

/// None: Windows does not tell.
pub fn gate(program: &Path, port: u16) -> Option<Gate> {
    let policy = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(RULES).ok()?;
    let now = networks()?;
    let rules: Vec<String> = (policy.open_subkey("FirewallRules").ok()?.enum_values().flatten())
        .map(|(_, value)| value.to_string())
        .collect();
    let program = program.to_string_lossy().to_lowercase();
    // What is forbidden once is forbidden, and what nobody allows is not allowed.
    let lets_in = |(_, kind, key): &(i32, &str, &str)| {
        let on: u32 = policy.open_subkey(key).and_then(|k| k.get_value("EnableFirewall")).unwrap_or(1);
        let said: Vec<bool> = rules.iter().filter_map(|r| says(r, &program, port, kind)).collect();
        on == 0 || (!said.is_empty() && said.iter().all(|allows| *allows))
    };
    let mut here = KINDS.iter().filter(|(number, ..)| now & number != 0);
    let public = now & 4 != 0;
    Some(Gate { open: here.all(lets_in), public })
}

#[test]
fn what_a_rule_says() {
    let rule =
        r"v2.33|Action=Block|Active=TRUE|Dir=In|Protocol=6|Profile=Public|App=C:\Kaeru\kaeru-service.exe|Name=x|";
    let program = r"c:\kaeru\kaeru-service.exe";
    let of = |rule: &str| says(rule, program, 22838, "Public");
    assert_eq!(of(rule), Some(false));
    assert_eq!(of(&rule.replace("Block", "Allow")), Some(true));
    assert_eq!(says(rule, program, 22838, "Private"), None);
    assert_eq!(of(&rule.replace("Profile=Public|", "")), Some(false), "without a kind it is for all of them");
    for (a, b) in [("TRUE", "FALSE"), ("Dir=In", "Dir=Out"), ("Protocol=6", "Protocol=17"), ("kaeru-service", "other")]
    {
        assert_eq!(of(&rule.replace(a, b)), None, "{b}");
    }
    let port = |p: &str| of(&format!("v2.33|Action=Allow|Active=TRUE|Dir=In|Protocol=6|LPort={p}|Name=x|"));
    assert_eq!((port("22838"), port("22000-23000"), port("80"), port("RPC")), (Some(true), Some(true), None, None));
    assert_eq!(of("v2.33|Action=Allow|Active=TRUE|Dir=In|Protocol=6|Name=for something else|"), None);
}

#[test]
fn windows_tells() {
    let gate = gate(Path::new(r"C:\nowhere\nobody.exe"), 22838).expect("an answer");
    println!("{gate:?}");
}
