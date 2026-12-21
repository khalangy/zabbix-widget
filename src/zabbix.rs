//! Interrogation de l'API Zabbix (JSON-RPC, auth Bearer, Zabbix >= 6.0).
//!
//! Écarte les problèmes « fantômes » que l'interface Zabbix masque mais que
//! l'API renvoie : trigger désactivé, hôte désactivé, item désactivé,
//! dépendance en problème. Écarte aussi les intitulés correspondant aux motifs
//! `ignore_problems` de la config (joker `*`, sinon correspondance exacte).

use serde::Deserialize;

#[derive(Debug, Clone)]
pub struct Problem {
    pub eventid: String,
    pub host: String,
    pub name: String,
    pub severity: u8,
    pub clock: i64,
}

// ---- Structures de deserialisation brutes ----

#[derive(Deserialize)]
struct RpcResponse<T> {
    result: Option<T>,
    error: Option<RpcError>,
}

#[derive(Deserialize)]
struct RpcError {
    message: String,
    #[serde(default)]
    data: String,
}

#[derive(Deserialize)]
struct RawProblem {
    eventid: String,
    objectid: String,
    name: String,
    severity: String,
    clock: String,
}

#[derive(Deserialize)]
struct RawTrigger {
    triggerid: String,
    /// "0" = actif, "1" = desactive (l'UI masque ses problemes).
    #[serde(default)]
    status: String,
    #[serde(default)]
    hosts: Vec<RawHost>,
    #[serde(default)]
    dependencies: Vec<RawDep>,
    #[serde(default)]
    items: Vec<RawItem>,
}

#[derive(Deserialize)]
struct RawHost {
    host: String,
    status: String,
}

#[derive(Deserialize)]
struct RawDep {
    #[serde(default)]
    value: String,
}

#[derive(Deserialize)]
struct RawItem {
    status: String,
}

/// Point d'entree : renvoie la liste des problemes reels, triee (severite puis anciennete).
///
/// Tous les paramètres viennent de la config (URL/token déjà résolus env > fichier).
/// `groups` : noms (joker `*`) ou ids ; vide = tous les groupes visibles par le token.
pub async fn fetch(
    base: String,
    token: String,
    groups: Vec<String>,
    severities: Vec<u8>,
    ignore: Vec<String>,
) -> Result<Vec<Problem>, String> {
    if base.trim().is_empty() {
        return Err("URL Zabbix non configurée (réglages ou ZABBIX_URL)".to_string());
    }
    if token.trim().is_empty() {
        return Err("token Zabbix non configuré (réglages ou ZABBIX_TOKEN)".to_string());
    }

    let endpoint = if base.ends_with(".php") {
        base
    } else {
        format!("{}/api_jsonrpc.php", base.trim_end_matches('/'))
    };

    let client = reqwest::Client::new();

    // Noms de groupes -> identifiants (vide = pas de filtre).
    let group_ids = resolve_groups(&client, &endpoint, &token, &groups).await?;

    // --- 1. Problemes actifs, ack/suppressed filtres serveur ---
    let mut prob_params = serde_json::json!({
        "output": ["eventid", "objectid", "name", "severity", "clock"],
        "severities": severities,
        "recent": false,
        "acknowledged": false,
        "suppressed": false,
        "sortfield": ["eventid"],
        "sortorder": "DESC",
        "limit": 200
    });
    if !group_ids.is_empty() {
        prob_params["groupids"] = serde_json::json!(group_ids);
    }
    let raw_problems: Vec<RawProblem> =
        call(&client, &endpoint, &token, "problem.get", prob_params).await?;

    // Motifs a ignorer (config) avant de resoudre les triggers.
    let raw_problems: Vec<RawProblem> = raw_problems
        .into_iter()
        .filter(|p| !is_ignored(&p.name, &ignore))
        .collect();

    if raw_problems.is_empty() {
        return Ok(Vec::new());
    }

    // --- 2. Triggers : hote + dependances + items en un seul appel ---
    let trigger_ids: Vec<&str> = raw_problems.iter().map(|p| p.objectid.as_str()).collect();
    let trig_params = serde_json::json!({
        "output": ["triggerid", "status"],
        "triggerids": trigger_ids,
        "selectHosts": ["host", "status"],
        "selectDependencies": "extend",
        "selectItems": ["status"]
    });
    let triggers: Vec<RawTrigger> =
        call(&client, &endpoint, &token, "trigger.get", trig_params).await?;

    // Index trigger -> (hote, fantome ?)
    let mut index: std::collections::HashMap<String, (String, bool)> =
        std::collections::HashMap::new();
    for t in triggers {
        let trigger_disabled = t.status == "1";
        let host_disabled = t.hosts.iter().any(|h| h.status == "1");
        let item_disabled = t.items.iter().any(|i| i.status == "1");
        let dep_active = t.dependencies.iter().any(|d| d.value == "1");
        let ghost = trigger_disabled || host_disabled || item_disabled || dep_active;
        let host = t
            .hosts
            .first()
            .map(|h| h.host.clone())
            .unwrap_or_else(|| "?".to_string());
        index.insert(t.triggerid, (host, ghost));
    }

    // --- 3. Assemblage final, fantomes ecartes ---
    let mut out: Vec<Problem> = raw_problems
        .into_iter()
        .filter_map(|p| match index.get(&p.objectid) {
            Some((_, true)) => None, // fantome
            Some((host, false)) => Some(Problem {
                eventid: p.eventid,
                host: host.clone(),
                name: p.name,
                severity: p.severity.parse().unwrap_or(0),
                clock: p.clock.parse().unwrap_or(0),
            }),
            // Trigger introuvable : on garde, hote inconnu.
            None => Some(Problem {
                eventid: p.eventid,
                host: "?".to_string(),
                name: p.name,
                severity: p.severity.parse().unwrap_or(0),
                clock: p.clock.parse().unwrap_or(0),
            }),
        })
        .collect();

    // Tri : severite decroissante, puis plus ancien d'abord (clock croissant).
    out.sort_by(|a, b| b.severity.cmp(&a.severity).then(a.clock.cmp(&b.clock)));
    Ok(out)
}

/// L'intitulé correspond-il à l'un des motifs ?
#[derive(Deserialize)]
struct RawGroup {
    groupid: String,
    name: String,
}

/// Entrees de la config rangees par nature : identifiant numerique, nom exact,
/// motif avec joker `*`.
fn split_group_entries(entries: &[String]) -> (Vec<String>, Vec<String>, Vec<String>) {
    let (mut ids, mut names, mut patterns) = (Vec::new(), Vec::new(), Vec::new());
    for e in entries.iter().map(|e| e.trim()).filter(|e| !e.is_empty()) {
        if e.chars().all(|c| c.is_ascii_digit()) {
            ids.push(e.to_string());
        } else if e.contains('*') {
            patterns.push(e.to_string());
        } else {
            names.push(e.to_string());
        }
    }
    (ids, names, patterns)
}

/// Resout les groupes de la config en identifiants. Un nom ou un motif sans
/// aucun groupe correspondant est une erreur : l'ignorer silencieusement
/// ferait afficher les problemes de tous les groupes.
async fn resolve_groups(
    client: &reqwest::Client,
    endpoint: &str,
    token: &str,
    entries: &[String],
) -> Result<Vec<String>, String> {
    let (mut ids, names, patterns) = split_group_entries(entries);

    if !names.is_empty() {
        let found: Vec<RawGroup> = call(
            client,
            endpoint,
            token,
            "hostgroup.get",
            serde_json::json!({"output": ["groupid", "name"], "filter": {"name": names}}),
        )
        .await?;
        for n in &names {
            match found.iter().find(|g| &g.name == n) {
                Some(g) => ids.push(g.groupid.clone()),
                None => return Err(format!("groupe Zabbix introuvable : {n}")),
            }
        }
    }

    for pat in &patterns {
        let found: Vec<RawGroup> = call(
            client,
            endpoint,
            token,
            "hostgroup.get",
            serde_json::json!({
                "output": ["groupid", "name"],
                "search": {"name": pat},
                "searchWildcardsEnabled": true
            }),
        )
        .await?;
        // La recherche Zabbix est une recherche de sous-chaine : on garde
        // seulement les noms qui correspondent entierement au motif.
        let matched: Vec<&RawGroup> = found.iter().filter(|g| glob_match(pat, &g.name)).collect();
        if matched.is_empty() {
            return Err(format!("aucun groupe Zabbix ne correspond à : {pat}"));
        }
        ids.extend(matched.into_iter().map(|g| g.groupid.clone()));
    }

    ids.sort();
    ids.dedup();
    Ok(ids)
}

fn is_ignored(name: &str, patterns: &[String]) -> bool {
    patterns.iter().any(|p| glob_match(p, name))
}

/// Correspondance avec joker `*` uniquement (toute suite de caractères).
/// Sans `*`, c'est une égalité stricte : pratique pour cibler un intitulé
/// exact sans avaler ses variantes plus longues.
fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star: Option<usize> = None;
    let mut mark = 0usize;
    while ti < t.len() {
        if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ti;
            pi += 1;
        } else if pi < p.len() && p[pi] == t[ti] {
            pi += 1;
            ti += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_without_wildcard() {
        let pat = "La machine doit être redémarrée (mise à jour de sécurité)";
        assert!(glob_match(pat, pat));
        // Les variantes plus longues ne doivent PAS être avalées.
        assert!(!glob_match(
            pat,
            "La machine doit être redémarrée depuis plus de 7 jours (mise à jour de sécurité)"
        ));
    }

    #[test]
    fn wildcard_prefix_and_infix() {
        let pat = "Datastore ssd-*espace libre <*";
        assert!(glob_match(pat, "Datastore ssd-03: espace libre < 10%"));
        assert!(!glob_match(pat, "Datastore hdd-01: espace libre < 10%"));
        assert!(!glob_match(pat, "Datastore ssd-03: OK"));
    }

    #[test]
    fn star_edge_cases() {
        assert!(glob_match("*", ""));
        assert!(glob_match("*", "n'importe quoi"));
        assert!(glob_match("a*b*c", "a--b--c"));
        assert!(!glob_match("a*b*c", "a--c--b"));
        assert!(glob_match(
            "*JBoss*",
            "Le service JBoss SUB n'est pas disponible"
        ));
    }

    #[test]
    fn group_entries_are_classified() {
        let e: Vec<String> = ["541", " ENV_PROD ", "ENV_*", "", "Mon groupe"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let (ids, names, patterns) = split_group_entries(&e);
        assert_eq!(ids, vec!["541"]);
        assert_eq!(names, vec!["ENV_PROD", "Mon groupe"]);
        assert_eq!(patterns, vec!["ENV_*"]);
    }

    #[test]
    fn is_ignored_any() {
        let pats = vec!["foo".to_string(), "bar*".to_string()];
        assert!(is_ignored("foo", &pats));
        assert!(is_ignored("barbecue", &pats));
        assert!(!is_ignored("foobar", &pats));
    }
}

/// Un appel JSON-RPC generique avec auth Bearer.
async fn call<T: serde::de::DeserializeOwned>(
    client: &reqwest::Client,
    endpoint: &str,
    token: &str,
    method: &str,
    params: serde_json::Value,
) -> Result<T, String> {
    let body = serde_json::json!({
        "jsonrpc": "2.0",
        "method": method,
        "params": params,
        "id": 1
    });

    let resp = client
        .post(endpoint)
        .bearer_auth(token)
        .json(&body)
        .send()
        .await
        .map_err(|e| format!("{method}: {e}"))?;

    let parsed: RpcResponse<T> = resp
        .json()
        .await
        .map_err(|e| format!("{method} (parse): {e}"))?;

    if let Some(err) = parsed.error {
        return Err(format!("{method}: {} {}", err.message, err.data));
    }
    parsed
        .result
        .ok_or_else(|| format!("{method}: réponse vide"))
}
