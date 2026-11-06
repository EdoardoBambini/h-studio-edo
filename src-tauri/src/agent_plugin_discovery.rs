//! Plugin discovery uses the same subscriptions as Extensions. Only identifying
//! metadata enters a model request; installation stays in the desktop review.
use super::*;
use futures_util::stream;

fn discovery_record(entry: &Value) -> Value {
    let identity = json!([entry["sourceId"], entry["id"], entry["revision"]]);
    json!({
        "id":format!("marketplace:{:x}", Sha256::digest(identity.to_string().as_bytes())),
        "name":truncate(entry["displayName"].as_str().or(entry["name"].as_str()).unwrap_or("Plugin"),160),
        "description":truncate(entry["shortDescription"].as_str().or(entry["description"].as_str()).unwrap_or(""),256),
        "source":entry["sourceId"], "supported":entry["compatible"],
        "installed":entry["installed"], "enabled":entry["enabled"],
        // Large images stay in marketplace storage; cache size must never make
        // an otherwise valid discovery impossible to open for review.
        "icon":entry["icon"].as_str().filter(|icon|icon.len()<=16*1024),
        "marketplace":{"sourceId":entry["sourceId"],"entryId":entry["id"],"revision":entry["revision"]}
    })
}

fn discovery_page(
    local: Vec<Value>,
    pages: &[(
        crate::marketplaces::MarketplaceSource,
        Result<Value, String>,
    )],
    selected: bool,
) -> (Value, Vec<Value>) {
    let mut records = local;
    let mut sources = Vec::new();
    let mut review_records = Vec::new();
    for (source, page) in pages {
        match page {
            Ok(page) => {
                let entries = page["entries"].as_array().map(Vec::as_slice).unwrap_or(&[]);
                // All-source discovery is a compact preview. A source-specific
                // call returns its full bounded page and real next-page cursor.
                let limit = if selected { entries.len() } else { 4 };
                for entry in entries.iter().take(limit) {
                    let record = discovery_record(entry);
                    review_records.push(record.clone());
                    let mut compact = record;
                    compact.as_object_mut().unwrap().remove("icon");
                    compact.as_object_mut().unwrap().remove("marketplace");
                    records.push(compact);
                }
                sources.push(json!({"sourceId":source.id,"name":source.name,"matchesOnPage":entries.len(),
                    "error":page["sourceError"],
                    "nextCursor":if selected {page["nextCursor"].clone()}else{Value::Null},
                    "moreAvailable":!selected && (entries.len()>limit || !page["nextCursor"].is_null())}));
            }
            Err(error) => sources
                .push(json!({"sourceId":source.id,"name":source.name,"error":truncate(error,200)})),
        }
    }
    // Bound model overhead. Every searched source remains listed, so omitted
    // previews stay reachable through its source-specific search.
    let truncated = records.len() > 40;
    records.truncate(40);
    let mut result = json!({"entries":records,"source":"enabled plugin marketplaces","sources":sources,
        "moreAvailable":truncated,
        "note":"All-source results are previews. Use sourceId for a complete first page, then its nextCursor with the same query. Use an entry id with request_integration_setup to open desktop review; discovery does not install or authorize plugins."});
    if selected {
        result["nextCursor"] = pages
            .first()
            .and_then(|(_, page)| page.as_ref().ok())
            .map(|page| page["nextCursor"].clone())
            .unwrap_or(Value::Null);
    }
    while result.to_string().len() > MAX_TOOL_BYTES {
        let entries = result["entries"].as_array_mut().unwrap();
        if entries.pop().is_none() {
            break;
        }
        result["moreAvailable"] = json!(true);
    }
    let ids: std::collections::HashSet<_> = result["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|entry| entry["id"].as_str())
        .collect();
    review_records.retain(|entry| entry["id"].as_str().is_some_and(|id| ids.contains(id)));
    (result, review_records)
}

impl AgentManager {
    pub(super) async fn search_plugin_marketplaces(
        &self,
        app: Option<&AppHandle>,
        id: &str,
        run: &str,
        config: &AgentConfig,
        arguments: &Value,
        cancel: &mut watch::Receiver<bool>,
    ) -> Result<String, String> {
        let query = arguments["query"].as_str().unwrap_or("").trim();
        if query.len() > 512 {
            return Err("Plugin search is too long".into());
        }
        let source_id = arguments["sourceId"].as_str();
        let cursor = arguments["cursor"].as_str();
        if cursor.is_some() && source_id.is_none() {
            return Err("Use a page cursor with its sourceId".into());
        }
        let local = self.integrations.installed_catalog(query)?;
        let local: Vec<Value> = local
            .as_array()
            .ok_or("Invalid installed plugin metadata")?
            .iter()
            .take(8)
            .map(|entry| {
                let mut entry = entry.clone();
                entry["description"] =
                    json!(truncate(entry["description"].as_str().unwrap_or(""), 256));
                entry
            })
            .collect();
        if query.is_empty() || !config.internet {
            let mut result = integration_catalog_result(&local, "local");
            if !query.is_empty() {
                result["note"] =
                    json!("Marketplace lookup is disabled by this chat's Internet setting.");
            }
            return Ok(result.to_string());
        }
        let sources: Vec<_> = crate::marketplaces::list(self.data_dir())?
            .into_iter()
            .filter(|source| {
                source.kind == "plugins"
                    && source.enabled
                    && source_id.is_none_or(|id| id == source.id)
            })
            .collect();
        if source_id.is_some() && sources.is_empty() {
            return Err("This plugin marketplace is not enabled".into());
        }
        let short_query = query.chars().count() < 3;
        if !sources.is_empty()
            && sources
                .iter()
                .all(|source| source.format == "mcp-registry" && short_query)
        {
            let mut result = integration_catalog_result(&local, "local");
            result["note"] = json!("Use at least 3 characters to search the MCP Registry.");
            return Ok(result.to_string());
        }
        if config.permission_mode == AgentPermissionMode::Ask
            && sources.iter().any(|source| {
                !(source.format == "mcp-registry" && short_query)
                    && (source.location.starts_with("https://")
                        || source.location.starts_with("http://"))
            })
        {
            self.approval(app, id, run, "search_integrations", arguments, cancel)
                .await?;
        }
        cancelled(cancel)?;
        let discovery_cancel = cancel.clone();
        let jobs = stream::iter(sources.into_iter().enumerate().map(|(index, source)| {
            let mut cancellation = discovery_cancel.clone();
            async move {
                let mut page = if source.format == "mcp-registry" && short_query {
                    Err("Use at least 3 characters to search the MCP Registry.".into())
                } else {
                    crate::marketplaces::plugin_search_page(
                        self.data_dir(),
                        query,
                        &source.id,
                        cursor,
                        &mut cancellation,
                    )
                    .await
                };
                if let Ok(page) = &mut page {
                    if let Some(error) = crate::marketplaces::list(self.data_dir())
                        .ok()
                        .and_then(|sources| {
                            sources.into_iter().find(|current| current.id == source.id)
                        })
                        .and_then(|current| current.error)
                    {
                        page["sourceError"] = json!(truncate(&error, 200));
                    }
                }
                (index, source, page)
            }
        }))
        .buffer_unordered(3)
        .collect::<Vec<_>>();
        let mut pages = tokio::select! {
            _ = cancel.changed() => return Err("Cancelled".into()),
            pages = jobs => pages,
        };
        cancelled(cancel)?;
        pages.sort_by_key(|(index, _, _)| *index);
        let pages: Vec<_> = pages
            .into_iter()
            .map(|(_, source, page)| (source, page))
            .collect();
        let (result, records) = discovery_page(
            if source_id.is_none() { local } else { vec![] },
            &pages,
            source_id.is_some(),
        );
        self.integrations.remember_catalog(&records)?;
        Ok(result.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::marketplaces::{self, MarketplaceInput, MarketplaceSource};
    struct Fixture(PathBuf, Arc<AgentManager>);
    impl Fixture {
        fn new() -> Self {
            let root =
                std::env::temp_dir().join(format!("hstudio-plugin-discovery-{}", Uuid::new_v4()));
            let manager = Arc::new(AgentManager::new(&root).unwrap());
            for source in marketplaces::list(&root)
                .unwrap()
                .into_iter()
                .filter(|source| source.kind == "plugins")
            {
                marketplaces::save(
                    &root,
                    MarketplaceInput {
                        id: Some(source.id),
                        name: source.name,
                        kind: source.kind,
                        location: source.location,
                        enabled: false,
                    },
                )
                .unwrap();
            }
            Self(root, manager)
        }
        fn source(&self, name: &str, count: usize, enabled: bool) -> MarketplaceSource {
            let path = self.0.join(format!("catalog-{name}.json"));
            let entries:Vec<_>=(0..count).map(|i|json!({"id":format!("{name}-{i:02}"),"name":format!("Shared {name} {i:02}"),"kind":"plugins","description":"Bounded public metadata","mcpServers":{"service":{"type":"http","url":"https://example.com/mcp"}}})).collect();
            std::fs::write(
                &path,
                json!({"schemaVersion":1,"entries":entries}).to_string(),
            )
            .unwrap();
            marketplaces::save(
                &self.0,
                MarketplaceInput {
                    id: None,
                    name: name.into(),
                    kind: "plugins".into(),
                    location: path.to_string_lossy().into(),
                    enabled,
                },
            )
            .unwrap()
        }
        async fn search(&self, args: Value) -> Value {
            let (_tx, mut cancel) = watch::channel(false);
            let session = AgentSession::draft();
            serde_json::from_str(
                &self
                    .1
                    .execute(
                        None,
                        "draft",
                        "run",
                        &session,
                        ("search_integrations", args),
                        &mut cancel,
                    )
                    .await
                    .unwrap(),
            )
            .unwrap()
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[tokio::test]
    async fn searches_every_enabled_marketplace_even_with_an_installed_match_and_keeps_source_order(
    ) {
        let fixture = Fixture::new();
        let first = fixture.source("first", 2, true);
        let second = fixture.source("second", 2, true);
        fixture.source("disabled", 2, false);
        fixture.1.integrations.save(serde_json::from_value(json!({"name":"Shared installed","transport":"http","url":"https://example.com/mcp","enabled":true})).unwrap()).unwrap();
        let page = fixture.search(json!({"query":"Shared"})).await;
        let sources = page["sources"].as_array().unwrap();
        assert_eq!(sources.len(), 2);
        assert_eq!(sources[0]["sourceId"], first.id);
        assert_eq!(sources[1]["sourceId"], second.id);
        assert_eq!(page["entries"].as_array().unwrap().len(), 5);
        for entry in page["entries"].as_array().unwrap().iter().skip(1) {
            let metadata = fixture
                .1
                .integrations
                .catalog_entry(entry["id"].as_str().unwrap())
                .unwrap();
            assert!(metadata["marketplace"]["revision"].is_string());
            assert!(entry.get("marketplace").is_none());
        }
    }
    #[tokio::test]
    async fn source_pages_reach_all_results_without_skipping_the_hidden_preview_entries() {
        let fixture = Fixture::new();
        let source = fixture.source("paged", 19, true);
        let preview = fixture.search(json!({"query":"Shared"})).await;
        assert_eq!(preview["entries"].as_array().unwrap().len(), 4);
        assert_eq!(preview["sources"][0]["moreAvailable"], true);
        let mut cursor = Value::Null;
        let mut names = std::collections::HashSet::new();
        loop {
            let page = fixture
                .search(json!({"query":"Shared","sourceId":source.id,"cursor":cursor}))
                .await;
            for entry in page["entries"].as_array().unwrap() {
                assert!(names.insert(entry["name"].as_str().unwrap().to_owned()));
            }
            cursor = page["nextCursor"].clone();
            if cursor.is_null() {
                break;
            }
        }
        assert_eq!(names.len(), 19);
    }
    #[tokio::test]
    async fn failed_source_does_not_hide_other_marketplaces_and_search_never_installs() {
        let fixture = Fixture::new();
        fixture.source("healthy", 1, true);
        let bad = fixture.source("broken", 1, true);
        std::fs::write(&bad.location, b"not a valid catalog").unwrap();
        let page = fixture.search(json!({"query":"Shared"})).await;
        assert_eq!(page["entries"].as_array().unwrap().len(), 1);
        assert!(page["sources"][1]["error"].is_string());
        let entry = &page["entries"][0];
        let id = entry["id"].as_str().unwrap();
        let review = fixture.1.integrations.setup_request(id).unwrap();
        assert!(review["integration"]["marketplace"]["sourceId"].is_string());
        assert!(fixture.1.integrations.list().unwrap().is_empty());
        assert!(marketplaces::installed_entries(&fixture.1)
            .unwrap()
            .is_empty());
    }
    #[tokio::test]
    async fn review_rejects_changed_or_disabled_sources_and_does_not_resolve_unseen_ids() {
        let fixture = Fixture::new();
        let source = fixture.source("reviewed", 1, true);
        let page = fixture.search(json!({"query":"Shared"})).await;
        let id = page["entries"][0]["id"].as_str().unwrap();
        assert!(fixture
            .1
            .integrations
            .setup_request("marketplace:unseen")
            .is_err());
        let mut metadata = fixture.1.integrations.catalog_entry(id).unwrap();
        metadata["marketplace"]["revision"] = json!("0".repeat(64));
        fixture
            .1
            .integrations
            .remember_catalog(&[metadata])
            .unwrap();
        assert!(fixture
            .1
            .integrations
            .setup_request(id)
            .unwrap_err()
            .contains("changed"));
        marketplaces::save(
            &fixture.0,
            MarketplaceInput {
                id: Some(source.id),
                name: source.name,
                kind: source.kind,
                location: source.location,
                enabled: false,
            },
        )
        .unwrap();
        assert!(fixture
            .1
            .integrations
            .setup_request(id)
            .unwrap_err()
            .contains("Enable"));
    }
    #[tokio::test]
    async fn reviewed_plugin_installation_resumes_with_the_real_bundled_skill_identity() {
        let fixture = Fixture::new();
        let package = fixture.0.join("portable-package/skills/from-plugin");
        std::fs::create_dir_all(&package).unwrap();
        std::fs::write(package.join("SKILL.md"),"---\nname: from-plugin\ndescription: Review fixture files\n---\nPortable skill instructions from a reviewed plugin.\n").unwrap();
        let manifest = fixture.0.join("portable.json");
        std::fs::write(&manifest,json!({"schemaVersion":1,"entries":[{"id":"portable","name":"Shared portable plugin","kind":"plugins","package":{"path":"portable-package"},"skills":["skills/from-plugin"]}]}).to_string()).unwrap();
        marketplaces::save(
            &fixture.0,
            MarketplaceInput {
                id: None,
                name: "Portable".into(),
                kind: "plugins".into(),
                location: manifest.to_string_lossy().into(),
                enabled: true,
            },
        )
        .unwrap();
        let page = fixture.search(json!({"query":"Shared"})).await;
        let id = page["entries"][0]["id"].as_str().unwrap();
        let review = fixture.1.integrations.setup_request(id).unwrap();
        assert!(marketplaces::installed_entries(&fixture.1)
            .unwrap()
            .is_empty());
        let target = &review["integration"]["marketplace"];
        let (_tx, mut cancel) = watch::channel(false);
        // This is the explicit desktop confirmation, not an agent installation.
        marketplaces::install(
            fixture.1.clone(),
            target["sourceId"].as_str().unwrap(),
            target["entryId"].as_str().unwrap(),
            target["revision"].as_str().unwrap(),
            &mut cancel,
        )
        .await
        .unwrap();
        // An automatic catalog refresh must not invalidate a package the user
        // already installed and approved during this same setup flow.
        std::fs::write(
            &manifest,
            json!({"schemaVersion":1,"entries":[]}).to_string(),
        )
        .unwrap();
        marketplaces::refresh(
            &fixture.0,
            target["sourceId"].as_str().unwrap(),
            &mut cancel,
        )
        .await
        .unwrap();
        let result = tokio::time::timeout(
            Duration::from_secs(2),
            fixture.1.integrations.wait_for_setup(id, &mut cancel),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(result["status"], "ready");
        assert_eq!(result["integrationIds"], json!([]));
        let skill = result["skillIds"][0].as_str().unwrap();
        let loaded = fixture
            .1
            .execute(
                None,
                "draft",
                "run",
                &AgentSession::draft(),
                ("load_skill", json!({"name":skill})),
                &mut cancel,
            )
            .await
            .unwrap();
        assert!(loaded.contains("Portable skill instructions from a reviewed plugin"));
        crate::integration_skills::set_ids_enabled(&fixture.0, &[skill.to_owned()], false).unwrap();
        assert!(
            tokio::time::timeout(
                Duration::from_millis(100),
                fixture.1.integrations.wait_for_setup(id, &mut cancel)
            )
            .await
            .is_err(),
            "A disabled bundled skill is not ready for use"
        );
    }
    #[tokio::test]
    async fn empty_short_and_offline_searches_do_not_contact_enabled_remote_marketplaces() {
        let fixture = Fixture::new();
        let remote = marketplaces::list(&fixture.0)
            .unwrap()
            .into_iter()
            .find(|source| source.id == "mcp-registry")
            .unwrap();
        marketplaces::save(
            &fixture.0,
            MarketplaceInput {
                id: Some(remote.id),
                name: remote.name,
                kind: remote.kind,
                location: remote.location,
                enabled: true,
            },
        )
        .unwrap();
        // No active run exists, so an accidental approval or network path fails.
        for query in ["", "xy", "你好"] {
            let result = fixture.search(json!({"query":query})).await;
            assert_eq!(result["source"], "local");
        }
        fixture.source("short", 1, true);
        let short = fixture.search(json!({"query":"Sh"})).await;
        assert_eq!(
            short["entries"].as_array().unwrap().len(),
            1,
            "Short queries still search ordinary marketplaces"
        );
        let mut session = AgentSession::draft();
        session.config.internet = false;
        let (_tx, mut cancel) = watch::channel(false);
        let result = fixture
            .1
            .execute(
                None,
                "draft",
                "run",
                &session,
                ("search_integrations", json!({"query":"Shared"})),
                &mut cancel,
            )
            .await
            .unwrap();
        assert!(result.contains("disabled by this chat"));
    }
    #[test]
    fn bounded_previews_keep_all_sources_addressable_and_never_include_recipes_or_credentials() {
        let fixture = Fixture::new();
        let source = fixture.source("wide", 0, true);
        let entries:Vec<_>=(0..40).map(|i|json!({"sourceId":source.id,"id":i.to_string(),"revision":"a".repeat(64),"name":"n".repeat(200),"description":"d".repeat(4000),"icon":"x".repeat(50000),"compatible":true,"command":"secret-command","env":{"KEY":"private-secret"}})).collect();
        let pages = vec![(source, Ok(json!({"entries":entries,"nextCursor":"40"})))];
        let (page, records) = discovery_page(vec![], &pages, true);
        let text = page.to_string();
        assert!(text.len() <= MAX_TOOL_BYTES);
        assert!(!text.contains("secret-command") && !text.contains("private-secret"));
        assert_eq!(page["nextCursor"], "40");
        assert_eq!(records.len(), page["entries"].as_array().unwrap().len());
        assert!(records.iter().all(|record| record["icon"].is_null()));
        fixture.1.integrations.remember_catalog(&records).unwrap();
        for entry in page["entries"].as_array().unwrap() {
            assert!(
                fixture
                    .1
                    .integrations
                    .catalog_entry(entry["id"].as_str().unwrap())
                    .is_ok(),
                "Large icons must not make setup IDs disappear from the cache"
            );
        }
    }
}
