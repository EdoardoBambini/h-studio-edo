//! Small policy predicates shared by settings and model-file transactions.
//! Runtime state is checked by the owner; these helpers never start a model.
use crate::{library, settings::Settings};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

/// Options belonging to the router process, rather than one model profile.
pub(crate) fn runtime_process_settings_changed(previous: &Settings, next: &Settings) -> bool {
    previous.api_port != next.api_port
        || previous.runner_path != next.runner_path
        || previous.vulkan_memory_workaround != next.vulkan_memory_workaround
        || previous.cuda_larger_launch_queues != next.cuda_larger_launch_queues
        || previous.max_loaded_models != next.max_loaded_models
}

/// Changes to the budget used for subsequent model loads.
pub(crate) fn memory_settings_changed(previous: &Settings, next: &Settings) -> bool {
    previous.memory_policy_key() != next.memory_policy_key()
}

/// Options resolved into the router catalogue/presets and hot-reloaded together.
pub(crate) fn catalog_settings_changed(previous: &Settings, next: &Settings) -> bool {
    enabled_profiles_changed(previous, next)
        || previous.model_directories != next.model_directories
        || previous.context_size != next.context_size
        || previous.gpu_layers != next.gpu_layers
        || previous.device != next.device
        || previous.device_identities != next.device_identities
        || previous.model_idle_timeout_seconds != next.model_idle_timeout_seconds
        || fit_headroom(previous) != fit_headroom(next)
        // CPU/unified fit plans also depend on the physical/process RAM
        // budget; dedicated-device plans honor an explicit VRAM limit.
        // The subsequent exact preset diff leaves fixed and unaffected
        // aliases resident, so this predicate must not filter them out early.
        || memory_settings_changed(previous, next)
}

fn fit_headroom(settings: &Settings) -> u32 {
    settings.memory_gpu_fit_margin_mib()
}

/// Local configurations and API visibility both update the catalogue; table ordering does not.
/// This includes metadata changes; effective engine-option diffs are narrower.
pub(crate) fn enabled_profiles_changed(previous: &Settings, next: &Settings) -> bool {
    fn enabled(settings: &Settings) -> Vec<crate::settings::ModelProfile> {
        let mut profiles: Vec<_> = settings
            .effective_profiles()
            .into_iter()
            .collect();
        profiles.sort_by(|left, right| left.api_alias.cmp(&right.api_alias));
        profiles
    }
    enabled(previous) != enabled(next)
}

/// Labels, API visibility and per-request image size defaults can use atomic route publication. Model
/// identity, files, execution options and provider policies remain native
/// transactions even when their current preset happens to compare equal.
pub(crate) fn model_metadata_only_changed(previous: &Settings, next: &Settings) -> bool {
    fn execution(settings: &Settings) -> Settings {
        let mut settings = settings.clone();
        for profile in &mut settings.model_profiles { profile.name.clear(); profile.enabled = false; }
        settings.model_profiles.sort_by(|a, b| a.id.cmp(&b.id));
        for profile in &mut settings.image_profiles { profile.name.clear(); profile.enabled = false; profile.image_size = None; }
        settings.image_profiles.sort_by(|a, b| a.id.cmp(&b.id));
        settings
    }
    execution(previous) == execution(next)
}

/// Every profile referencing the selected files, including auxiliaries and disabled
/// profiles. Deletion must remove these references even when a different model
/// is loaded. Expand complete shard sets just as StagedDeletion does.
#[cfg(test)]
pub(crate) fn aliases_using_files(settings: &Settings, files: &[PathBuf]) -> Vec<String> {
    let targets: BTreeSet<_> = files
        .iter()
        .flat_map(|path| dependency_files(path))
        .collect();
    settings
        .effective_profiles()
        .into_iter()
        .filter_map(|profile| {
            profile.required_files()
                .map(Path::new)
                .flat_map(dependency_files)
                .any(|path| targets.contains(&path))
                .then(|| profile.api_alias.clone())
        })
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

pub(crate) fn path_uses_files(path: &str, files: &[PathBuf]) -> bool {
    let targets: BTreeSet<_> = files.iter().flat_map(|path| dependency_files(path)).collect();
    dependency_files(Path::new(path)).iter().any(|path| targets.contains(path))
}

fn dependency_files(path: &Path) -> Vec<PathBuf> {
    // Resolve a first-shard symlink before deriving siblings: its filename may
    // not itself contain the shard suffix.
    let mut path = canonical_identity(path);
    if let Some(file) = path.file_name().map(|file| file.to_string_lossy()) {
        if library::is_split_gguf(&file) {
            if let Some(index) = file.to_ascii_lowercase().rfind("-of-") {
                // Profiles occasionally reference a later shard. They still
                // depend on the complete GGUF, including its first shard.
                path =
                    path.with_file_name(format!("{}00001{}", &file[..index - 5], &file[index..]));
            }
        }
    }
    library::model_files(&path)
        .unwrap_or_else(|_| vec![path])
        .into_iter()
        .map(|path| canonical_identity(&path))
        .collect()
}

fn canonical_identity(path: &Path) -> PathBuf {
    if let Ok(canonical) = path.canonicalize() {
        return canonical;
    }
    // A stale shard may already be absent. Still resolve its existing parent
    // (for example macOS /var -> /private/var) so references remain comparable.
    let mut ancestor = path;
    while let Some(parent) = ancestor.parent() {
        if let Ok(canonical) = parent.canonicalize() {
            if let Ok(relative) = path.strip_prefix(parent) {
                return canonical.join(relative);
            }
        }
        ancestor = parent;
    }
    path.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{DraftProfile, ModelProfile};
    type SettingsChange = (&'static str, fn(&mut Settings));

    fn profile(alias: &str, path: &Path) -> ModelProfile {
        ModelProfile {
            id: alias.into(),
            api_alias: alias.into(),
            model_path: path.to_string_lossy().into(),
            ..Default::default()
        }
    }

    struct Directory(PathBuf);
    impl Directory {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "hstudio-provider-mutation-{}",
                uuid::Uuid::new_v4()
            ));
            std::fs::create_dir_all(&path).unwrap();
            Self(path.canonicalize().unwrap())
        }
    }
    impl Drop for Directory {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn atomic_metadata_publication_is_limited_to_names_visibility_and_row_order() {
        let previous=Settings { model_profiles:vec![profile("one",&std::env::temp_dir().join("model.gguf")),profile("two",&std::env::temp_dir().join("other.gguf"))],
            image_profiles:vec![crate::settings::ImageProfile {id:"image".into(),is_default:false,api_alias:"image".into(),name:"Image".into(),image_model_id:"a".repeat(64),enabled:true, image_size: None, }], ..Default::default() };
        let mut next=previous.clone();next.model_profiles[0].name="Renamed".into();next.model_profiles[0].enabled=false;next.model_profiles.reverse();
        next.image_profiles[0].name="Renamed image".into();next.image_profiles[0].enabled=false;
        next.image_profiles[0].image_size=Some(crate::settings::ImageSize {width:512,height:384});
        assert!(model_metadata_only_changed(&previous,&next));
        for change in [
            |settings:&mut Settings|settings.model_profiles[0].context_size=Some(8192),
            |settings:&mut Settings|settings.model_profiles[0].api_alias="different".into(),
            |settings:&mut Settings|settings.model_profiles[0].model_path=std::env::temp_dir().join("changed.gguf").to_string_lossy().into(),
            |settings:&mut Settings|settings.model_profiles[0].id="different-id".into(),
            |settings:&mut Settings|settings.model_profiles[0].is_default=true,
            |settings:&mut Settings|settings.model_idle_timeout_seconds+=1,
            |settings:&mut Settings|settings.image_profiles[0].id="other-image-id".into(),
            |settings:&mut Settings|settings.image_profiles[0].api_alias="other-image".into(),
            |settings:&mut Settings|settings.image_profiles[0].image_model_id="b".repeat(64),
        ] {
            let mut changed=next.clone();change(&mut changed);
            assert!(!model_metadata_only_changed(&previous,&changed));
        }
    }
    #[test]
    fn router_options_are_distinct_from_profiles_and_desktop_preferences() {
        let previous = Settings::default();
        let router_changes: [SettingsChange; 3] = [
            ("port", |s| s.api_port += 1),
            ("runtime", |s| s.runner_path = "/custom/runtime".into()),
            ("workaround", |s| {
                s.vulkan_memory_workaround = crate::settings::VulkanMemoryWorkaround::On
            }),
        ];
        for (name, change) in router_changes {
            let mut next = previous.clone();
            change(&mut next);
            assert!(runtime_process_settings_changed(&previous, &next), "{name}");
        }
        let mut next = previous.clone();
        next.close_to_tray = !next.close_to_tray;
        next.app_autostart = !next.app_autostart;
        next.runner_autostart = !next.runner_autostart;
        next.start_minimized = !next.start_minimized;
        next.runner_before_login = !next.runner_before_login;
        next.model_directories
            .push(std::env::temp_dir().to_string_lossy().into());
        next.download_directory = std::env::temp_dir().to_string_lossy().into();
        next.lan_access.enabled = !next.lan_access.enabled;
        next.ssh_access.enabled = !next.ssh_access.enabled;
        next.remote_chat.enabled = !next.remote_chat.enabled;
        next.model_profiles
            .push(profile("new", &std::env::temp_dir().join("model.gguf")));
        assert!(!runtime_process_settings_changed(&previous, &next));
        assert!(enabled_profiles_changed(&previous, &next));
    }

    #[test]
    fn memory_limits_can_change_without_restarting_the_process() {
        let previous = Settings {memory_protection_mode: crate::settings::MemoryProtectionMode::Custom, ..Default::default()};
        let changes: [SettingsChange; 4] = [
            ("ram reserve", |s| s.memory_reserve_mib = 2048),
            ("ram budget", |s| s.runner_memory_limit_mib = 8192),
            ("vram reserve", |s| s.vram_reserve_mib = 2048),
            ("vram budget", |s| s.runner_vram_limit_mib = 4096),
        ];
        for (name, change) in changes {
            let mut next = previous.clone();
            change(&mut next);
            assert!(memory_settings_changed(&previous, &next), "{name}");
            assert!(
                !runtime_process_settings_changed(&previous, &next),
                "{name}"
            );
            assert!(catalog_settings_changed(&previous, &next), "{name}: memory policy can also control an Auto preset's fit-target");
        }
        assert!(!memory_settings_changed(&previous, &previous));
    }

    #[test]
    fn disabling_protection_is_hot_and_rechecks_automatic_native_fit_margins() {
        let previous = Settings::default();
        let mut disabled = previous.clone();disabled.memory_protection_mode = crate::settings::MemoryProtectionMode::Off;
        assert!(memory_settings_changed(&previous, &disabled));
        assert!(!runtime_process_settings_changed(&previous, &disabled));
        assert!(catalog_settings_changed(&previous, &disabled));
        let custom = Settings {memory_protection_mode: crate::settings::MemoryProtectionMode::Custom, vram_reserve_mib: 2048, ..previous};
        let off = Settings {memory_protection_mode: crate::settings::MemoryProtectionMode::Off, ..custom.clone()};
        assert!(catalog_settings_changed(&custom, &off));
        assert!(!catalog_settings_changed(&off, &Settings {vram_reserve_mib: 4096, ..off.clone()}));
    }

    #[test]
    fn presets_ignore_saved_custom_edits_and_changes_remain_hot() {
        let previous = Settings::default();
        let mut hidden_custom = previous.clone();
        hidden_custom.memory_reserve_mib = 8192;
        hidden_custom.runner_memory_limit_mib = 4096;
        hidden_custom.vram_reserve_mib = 4096;
        hidden_custom.runner_vram_limit_mib = 8192;
        assert!(!memory_settings_changed(&previous, &hidden_custom));
        assert!(!catalog_settings_changed(&previous, &hidden_custom));
        for mode in [crate::settings::MemoryProtectionMode::Off, crate::settings::MemoryProtectionMode::Relaxed,
            crate::settings::MemoryProtectionMode::Strict, crate::settings::MemoryProtectionMode::Custom] {
            let next = Settings {memory_protection_mode:mode, ..hidden_custom.clone()};
            assert!(memory_settings_changed(&previous, &next));
            assert!(catalog_settings_changed(&previous, &next));
            assert!(!runtime_process_settings_changed(&previous, &next));
        }
    }

    #[test]
    fn catalogue_defaults_can_change_without_restarting_the_process() {
        let previous = Settings {memory_protection_mode: crate::settings::MemoryProtectionMode::Custom, ..Default::default()};
        let changes: [SettingsChange; 5] = [
            ("context", |s| s.context_size = 4096),
            ("layers", |s| s.gpu_layers = "0".into()),
            ("device", |s| s.device = "Vulkan0".into()),
            ("idle", |s| s.model_idle_timeout_seconds += 1),
            ("fit margin", |s| s.vram_reserve_mib = 2048),
        ];
        for (name, change) in changes {
            let mut next = previous.clone();
            change(&mut next);
            assert!(catalog_settings_changed(&previous, &next), "{name}");
            assert!(
                !runtime_process_settings_changed(&previous, &next),
                "{name}"
            );
        }
        let mut next = previous.clone();
        next.api_port += 1;
        assert!(!catalog_settings_changed(&previous, &next));
    }

    #[test]
    fn catalogue_changes_include_private_edits_ignore_order_and_detect_exposure() {
        let model = std::env::temp_dir().join("model.gguf");
        let previous = Settings {model_profiles: vec![profile("a", &model), profile("b", &model)], ..Default::default()};
        let mut next = previous.clone();
        next.model_profiles.reverse();
        assert!(!enabled_profiles_changed(&previous, &next));
        let mut disabled = profile("disabled", &model);
        disabled.enabled = false;
        next.model_profiles.push(disabled);
        assert!(enabled_profiles_changed(&previous, &next));
        next.model_profiles.last_mut().unwrap().temperature = Some(0.4);
        assert!(enabled_profiles_changed(&previous, &next));
        next.model_profiles.last_mut().unwrap().enabled = true;
        assert!(enabled_profiles_changed(&previous, &next));
        let mut changed = previous.clone();
        changed.model_profiles[0].name = "New display name".into();
        assert!(enabled_profiles_changed(&previous, &changed));
        changed = previous.clone();
        changed.model_profiles[0].temperature = Some(0.7);
        assert!(enabled_profiles_changed(&previous, &changed));
        changed = previous.clone();
        changed.model_profiles[0].enabled = false;
        assert!(enabled_profiles_changed(&previous, &changed));
    }

    #[test]
    fn deletion_dependencies_include_primary_draft_projector_and_split_references() {
        let root = Directory::new();
        let first = root.0.join("weights-00001-of-00003.gguf");
        let second = root.0.join("weights-00002-of-00003.gguf");
        let third = root.0.join("weights-00003-of-00003.gguf");
        let other = root.0.join("other.gguf");
        let projector = root.0.join("vision.gguf");
        for path in [&first, &second, &third, &other, &projector] {
            std::fs::write(path, []).unwrap();
        }
        let mut primary = profile("primary", &first);
        primary.draft = Some(DraftProfile {
            model_path: third.to_string_lossy().into(),
            ..Default::default()
        });
        let mut draft = profile("draft-user", &other);
        draft.draft = Some(DraftProfile {
            model_path: first.to_string_lossy().into(),
            ..Default::default()
        });
        let mut disabled = profile("disabled", &second);
        disabled.enabled = false;
        disabled.projector_path = Some(projector.to_string_lossy().into());
        let settings = Settings {
            model_profiles: vec![primary, draft, disabled, profile("unrelated", &other)],
            ..Default::default()
        };
        let expected = vec!["disabled", "draft-user", "primary"];
        assert_eq!(
            aliases_using_files(&settings, std::slice::from_ref(&first)),
            expected
        );
        assert_eq!(
            aliases_using_files(&settings, std::slice::from_ref(&third)),
            expected
        );
        assert_eq!(aliases_using_files(&settings, &[projector]), vec!["disabled"]);
        assert_eq!(aliases_using_files(&settings, &[]), Vec::<String>::new());
        // Missing files still retain exact references for stale-profile cleanup.
        std::fs::remove_file(&second).unwrap();
        assert_eq!(
            aliases_using_files(&settings, std::slice::from_ref(&first)),
            expected
        );
    }

    #[cfg(unix)]
    #[test]
    fn deletion_dependencies_resolve_symlinks_and_preserve_uppercase_unicode_shards() {
        let root = Directory::new();
        let first = root.0.join("İWEIGHTS-00001-OF-00002.GGUF");
        let second = root.0.join("İWEIGHTS-00002-OF-00002.GGUF");
        std::fs::write(&first, []).unwrap();
        std::fs::write(&second, []).unwrap();
        let link = root.0.join("linked.gguf");
        std::os::unix::fs::symlink(&first, &link).unwrap();
        let settings = Settings {
            model_profiles: vec![profile("linked", &link), profile("split", &first)],
            ..Default::default()
        };
        assert_eq!(
            aliases_using_files(&settings, &[second]),
            vec!["linked", "split"]
        );
        assert_eq!(
            aliases_using_files(&settings, &[first]),
            vec!["linked", "split"]
        );
        let alias_directory = root.0.join("alias-directory");
        std::os::unix::fs::symlink(&root.0, &alias_directory).unwrap();
        let mut stale = settings;
        stale.model_profiles.push(profile(
            "stale-shard",
            &alias_directory.join("İWEIGHTS-00002-OF-00002.GGUF"),
        ));
        std::fs::remove_file(root.0.join("İWEIGHTS-00002-OF-00002.GGUF")).unwrap();
        assert_eq!(
            aliases_using_files(&stale, &[root.0.join("İWEIGHTS-00001-OF-00002.GGUF")]),
            vec!["linked", "split", "stale-shard"]
        );
    }

    fn write_header(path: &Path) {
        let header = crate::library::test_gguf_descriptor();
        std::fs::write(path, header).unwrap();
    }

    fn prepare_download_history(state: &mut crate::CoreState) {
        state.downloads =
            std::sync::Arc::new(crate::downloads::Downloads::load(&state.data_dir).unwrap());
    }

    async fn delete_confirmed_model(
        state: &crate::CoreState,
        control: Option<&crate::service::TestControlState>,
        model: &crate::library::LocalModel,
        expected_size: u64,
    ) -> Result<serde_json::Value, String> {
        if let Some(control) = control {
            crate::service::test_dispatch(control.clone(), crate::service::TestControlRequest {
                version: crate::service::TEST_IPC_VERSION,
                method: "delete_model".into(),
                params: serde_json::json!({"id":model.id,"expectedSizeBytes":expected_size,"expectedModifiedAt":model.modified_at}),
            }).await
        } else {
            let state = state.clone();
            let model = model.clone();
            tokio::task::spawn_blocking(move || {
                state.delete_model(&model.id, expected_size, model.modified_at)
            })
            .await
            .unwrap()
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn empty_catalogue_deletion_checks_fingerprints_and_all_shared_dependencies_for_core_and_service(
    ) {
        for through_service in [false, true] {
            let directory = Directory::new();
            let models = directory.0.join("models");
            std::fs::create_dir_all(&models).unwrap();
            let first = models.join("shared-00001-of-00002.gguf");
            let second = models.join("shared-00002-of-00002.gguf");
            let other = models.join("other.gguf");
            for path in [&first, &second, &other] {
                write_header(path);
            }
            let mut primary = profile("primary", &first);
            primary.enabled = false;
            let mut draft = profile("draft-user", &other);
            draft.enabled = false;
            draft.draft = Some(DraftProfile {
                model_path: first.to_string_lossy().into(),
                ..Default::default()
            });
            let mut shard = profile("shard-reference", &second);
            shard.enabled = false;
            let mut keep = profile("keep", &other);
            keep.enabled = false;
            let mut state = crate::CoreState::new(
                directory.0.join("data"),
                directory.0.join("missing-resources"),
            )
            .unwrap();
            prepare_download_history(&mut state);
            let mut settings = state.settings_snapshot().unwrap();
            settings.api_port = std::net::TcpListener::bind("127.0.0.1:0")
                .unwrap()
                .local_addr()
                .unwrap()
                .port();
            settings.model_directories = vec![models.to_string_lossy().into()];
            settings.download_directory = models.to_string_lossy().into();
            settings.model_profiles = vec![primary, draft, shard, keep];
            state.persist_settings(settings.clone()).unwrap();
            let model = state
                .scan()
                .unwrap()
                .into_iter()
                .find(|model| model.path == first.to_string_lossy())
                .unwrap();
            state.start_runner().unwrap();
            let control =
                through_service.then(|| crate::service::TestControlState::new(state.clone(), true));
            let wrong =
                delete_confirmed_model(&state, control.as_ref(), &model, model.size_bytes + 1)
                    .await;
            assert!(wrong.unwrap_err().contains("changed"));
            assert!(first.is_file() && second.is_file() && other.is_file());
            assert_eq!(state.settings_snapshot().unwrap(), settings);
            assert_eq!(
                crate::settings::load(&state.data_dir.join("settings.json")).unwrap(),
                settings
            );
            assert!(state.is_runner_running());
            let deleted =
                delete_confirmed_model(&state, control.as_ref(), &model, model.size_bytes)
                    .await
                    .unwrap();
            let remaining = state.settings_snapshot().unwrap();
            let healthy = state
                .client
                .get(format!("http://127.0.0.1:{}/health", settings.api_port))
                .send()
                .await
                .unwrap()
                .status()
                .is_success();
            state.stop_runner().unwrap();
            assert!(!first.exists() && !second.exists());
            assert!(other.is_file());
            assert_eq!(
                remaining
                    .model_profiles
                    .iter()
                    .map(|profile| profile.api_alias.as_str())
                    .collect::<Vec<_>>(),
                vec!["draft-user", "keep"]
            );
            assert!(remaining.model_profiles[0].draft.is_none());
            assert_eq!(
                crate::settings::load(&state.data_dir.join("settings.json")).unwrap(),
                remaining
            );
            assert_eq!(deleted["models"].as_array().unwrap().len(), 1);
            assert!(healthy);
        }
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn unrelated_files_can_be_deleted_without_changing_a_running_engine_for_core_and_service()
    {
        for through_service in [false, true] {
            let (directory, state, mut settings, model_path) =
                core_fixture("#!/bin/sh\nexec sleep 60\n");
            state.stop_runner().unwrap();
            let unrelated = directory.0.join("unrelated.gguf");
            write_header(&unrelated);
            let mut disabled = profile("not-exposed", &unrelated);
            disabled.enabled = false;
            settings.model_profiles = vec![profile("first", &model_path), disabled];
            state.persist_settings(settings.clone()).unwrap();
            let model = state
                .scan()
                .unwrap()
                .into_iter()
                .find(|model| model.path == unrelated.to_string_lossy())
                .unwrap();
            state.start_runner().unwrap();
            let pid = state.runner.lock().unwrap().child.as_ref().unwrap().id();
            let control =
                through_service.then(|| crate::service::TestControlState::new(state.clone(), true));
            let deleted =
                delete_confirmed_model(&state, control.as_ref(), &model, model.size_bytes).await;
            let after_pid = state
                .runner
                .lock()
                .unwrap()
                .child
                .as_ref()
                .map(std::process::Child::id);
            let running = state.is_runner_running();
            let remaining = state.settings_snapshot().unwrap();
            state.stop_runner().unwrap();
            assert!(deleted.is_ok(), "{}", deleted.unwrap_err());
            assert!(!unrelated.exists());
            assert!(model_path.is_file());
            assert_eq!(after_pid, Some(pid));
            assert!(running);
            assert_eq!(
                remaining.model_profiles,
                vec![settings.model_profiles[0].clone()]
            );
            assert_eq!(
                crate::settings::load(&state.data_dir.join("settings.json")).unwrap(),
                remaining
            );
        }
    }

    #[cfg(unix)]
    fn core_fixture(script: &str) -> (Directory, crate::CoreState, Settings, PathBuf) {
        use std::os::unix::fs::PermissionsExt;
        let directory = Directory::new();
        let model = directory.0.join("model.gguf");
        write_header(&model);
        let executable = directory.0.join("engine");
        std::fs::write(&executable, script).unwrap();
        std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut state =
            crate::CoreState::new(directory.0.join("data"), directory.0.join("resources")).unwrap();
        prepare_download_history(&mut state);
        let mut configuration = state.settings_snapshot().unwrap();
        configuration.api_port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        configuration.runner_path = executable.to_string_lossy().into();
        configuration.context_size = 4096;
        configuration.gpu_layers = "0".into();
        configuration.model_directories = vec![directory.0.to_string_lossy().into()];
        configuration.download_directory = directory.0.to_string_lossy().into();
        state.persist_settings(configuration.clone()).unwrap();
        state.start_runner().unwrap();
        (directory, state, configuration, model)
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn failed_first_engine_start_preserves_the_empty_api_and_saved_settings() {
        for changing_port in [false, true] {
            let (_directory, state, before, model) = core_fixture("#!/bin/sh\nsleep 1\nexit 42\n");
            let mut exposed = before.clone();
            exposed.model_profiles.push(profile("first", &model));
            if changing_port {
                exposed.api_port = std::net::TcpListener::bind("127.0.0.1:0")
                    .unwrap()
                    .local_addr()
                    .unwrap()
                    .port();
            }
            let owner = state.clone();
            let result = tokio::task::spawn_blocking(move || owner.persist_settings(exposed))
                .await
                .unwrap();
            let alive = state.is_runner_running();
            let saved = state.settings_snapshot().unwrap();
            let disk = crate::settings::load(&state.data_dir.join("settings.json")).unwrap();
            let health = state
                .client
                .get(format!("http://127.0.0.1:{}/health", before.api_port))
                .send()
                .await;
            let models = state
                .client
                .get(format!("http://127.0.0.1:{}/v1/models", before.api_port))
                .send()
                .await;
            state.stop_runner().unwrap();
            assert!(
                result.is_err(),
                "First exposure accepted a runtime that never became ready"
            );
            assert!(
                alive,
                "The healthy empty provider must survive failed first exposure"
            );
            assert_eq!(saved, before);
            assert_eq!(disk, before);
            assert!(health.unwrap().status().is_success());
            assert_eq!(
                models.unwrap().json::<serde_json::Value>().await.unwrap()["data"],
                serde_json::json!([])
            );
        }
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn first_engine_readiness_wait_keeps_core_snapshots_responsive() {
        use axum::{routing::any, Json, Router};
        use std::{
            sync::mpsc,
            time::{Duration, Instant},
        };
        let (directory, state, mut configuration, model) =
            core_fixture("#!/bin/sh\nprintf '%s\\n' \"$@\" > \"$0.args\"\nexec sleep 60\n");
        configuration.model_profiles.push(profile("first", &model));
        let owner = state.clone();
        let worker = std::thread::spawn(move || owner.persist_settings(configuration));
        let arguments = directory.0.join("engine.args");
        let started = Instant::now();
        let backend_port = loop {
            if let Ok(arguments) = std::fs::read_to_string(&arguments) {
                let arguments: Vec<_> = arguments.lines().collect();
                if let Some(index) = arguments.iter().position(|argument| *argument == "--port") {
                    if let Some(port) = arguments
                        .get(index + 1)
                        .and_then(|value| value.parse::<u16>().ok())
                    {
                        break port;
                    }
                }
            }
            assert!(
                started.elapsed() < Duration::from_secs(10),
                "Fixture engine was not launched"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        };
        let (send, receive) = mpsc::channel();
        let observer = state.clone();
        let reader = std::thread::spawn(move || {
            let started = Instant::now();
            let snapshot = tauri::async_runtime::block_on(observer.snapshot());
            let _ = send.send((started.elapsed(), snapshot));
        });
        // Keep the engine unready until the independent monitoring read returns.
        let observed = receive.recv_timeout(Duration::from_secs(2));
        let pending_before_readiness = !worker.is_finished();
        let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, backend_port))
            .await
            .unwrap();
        let app = Router::new().fallback(any(|uri: axum::http::Uri| async move {
            Json(if uri.path() == "/models" {
                serde_json::json!({"data":[{"id":"first","status":{"value":"unloaded"}}]})
            } else {
                serde_json::json!({"status":"ok"})
            })
        }));
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let saved = tokio::task::spawn_blocking(move || worker.join().unwrap())
            .await
            .unwrap();
        reader.join().unwrap();
        let running = state.is_runner_running();
        state.stop_runner().unwrap();
        server.abort();
        let (elapsed, snapshot) = observed
            .expect("First exposure blocked CoreState monitoring while waiting for the engine");
        assert!(elapsed < Duration::from_secs(2));
        assert_eq!(snapshot.unwrap()["runner"]["active"], true);
        assert!(
            pending_before_readiness,
            "First exposure must wait for actual engine readiness"
        );
        assert!(saved.is_ok(), "{}", saved.unwrap_err());
        assert!(running);
    }
}
