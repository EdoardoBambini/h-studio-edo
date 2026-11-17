//! Persisted model defaults and optional user-created variants. Discovery never
//! changes a configuration's identity, public visibility or explicit overrides.
use crate::{downloads::{self, Downloads}, gguf::ModelRole, library::LocalModel, settings::{self, AuxiliaryMode, DraftProfile, ImageProfile, ModelProfile, Settings}};
use std::{collections::{HashMap, HashSet}, path::{Path, PathBuf}};

pub(crate) fn path_identity(path: &str) -> PathBuf {
    Path::new(path).canonicalize().unwrap_or_else(|_| PathBuf::from(path))
}

/// The discovery root is an exact library registration, not the directory
/// containing the canonical weights: file-symlink imports can live elsewhere.
pub(crate) fn managed_source<'a>(settings: &'a Settings, profile: &'a ModelProfile) -> Option<&'a str> {
    if profile.is_default { return profile.discovery_directory.as_deref(); }
    settings.model_profiles.iter().find(|default| default.is_default && default.model_path == profile.model_path)
        .or_else(|| {
            let identity = path_identity(&profile.model_path);
            settings.model_profiles.iter().find(|default| default.is_default && path_identity(&default.model_path) == identity)
        }).and_then(|default| default.discovery_directory.as_deref())
}

pub(crate) fn discovery_available(settings: &Settings, profile: &ModelProfile) -> bool {
    managed_source(settings, profile).is_none_or(|source| {
        if !Path::new(source).is_dir() { return false; }
        if settings.model_directories.iter().any(|directory| directory == source) { return true; }
        let source = path_identity(source);
        settings.model_directories.iter().any(|directory| path_identity(directory) == source)
    })
}

/// Apply one editor's intent against the owner's latest settings. Unrelated
/// model discovery and preferences saved while the editor was open survive.
pub(crate) fn configuration_change(previous: &Settings, requested: &Settings, id: &str) -> Result<Settings, String> {
    if id.is_empty() || id.len() > 160 { return Err("Choose a model configuration to update".into()); }
    let text = requested.model_profiles.iter().find(|profile| profile.id == id);
    let image = requested.image_profiles.iter().find(|profile| profile.id == id);
    if text.is_none() && image.is_none() && (previous.model_profiles.iter().any(|profile| profile.id == id && profile.is_default)
        || previous.image_profiles.iter().any(|profile| profile.id == id && profile.is_default)) {
        return Err("Delete the model from Models to remove its default configuration.".into());
    }
    if text.is_some() && image.is_some() { return Err("Model configuration IDs must be unique".into()); }
    if text.is_some() && previous.image_profiles.iter().any(|profile| profile.id == id)
        || image.is_some() && previous.model_profiles.iter().any(|profile| profile.id == id) {
        return Err("A model configuration cannot change its model type".into());
    }
    let mut next = previous.clone();
    if let Some(profile) = text {
        if let Some(old) = next.model_profiles.iter_mut().find(|old| old.id == id) { *old = profile.clone(); }
        else { next.model_profiles.push(profile.clone()); }
    } else { next.model_profiles.retain(|profile| profile.id != id); }
    if let Some(profile) = image {
        if let Some(old) = next.image_profiles.iter_mut().find(|old| old.id == id) { *old = profile.clone(); }
        else { next.image_profiles.push(profile.clone()); }
    } else { next.image_profiles.retain(|profile| profile.id != id); }
    Ok(next)
}

pub(crate) fn annotate_library(settings: &Settings, models: &mut [LocalModel]) {
    let mut configurations = HashMap::<PathBuf, (Option<String>, Vec<String>, bool)>::new();
    for profile in &settings.model_profiles {
        let row = configurations.entry(path_identity(&profile.model_path)).or_default();
        if profile.is_default { row.0 = Some(profile.id.clone()); }
        row.1.push(profile.id.clone());
        row.2 |= profile.enabled;
    }
    for model in models {
        if let Some((default, ids, exposed)) = configurations.get(&path_identity(&model.path)) {
            model.default_configuration_id = default.clone();
            model.configuration_ids = ids.clone();
            model.exposed = *exposed;
        } else {
            model.default_configuration_id = None;
            model.configuration_ids.clear();
            model.exposed = false;
        }
    }
}

fn alias(base: &str, aliases: &mut HashSet<String>) -> String {
    let base: String = base.chars().take(140).map(|c| if c.is_ascii_alphanumeric() || "-_.".contains(c) {c} else {'-'}).collect();
    let base = if base.is_empty() { "model" } else { &base };
    let mut value = base.to_owned();
    let mut suffix = 2;
    while !aliases.insert(value.clone()) {
        value = format!("{base}-{suffix}");
        suffix += 1;
    }
    value
}

fn display_name(name: &str) -> String {
    let mut name: String = name.chars().filter(|character| !character.is_control()).collect();
    while name.len() > 320 { name.pop(); }
    name
}

fn pairings(profile: &mut ModelProfile, source: &Downloads, model: &LocalModel, models: &[LocalModel]) {
    let vision = profile.vision_mode == Some(AuxiliaryMode::Auto) && profile.projector_path.is_none();
    let acceleration = profile.acceleration_mode == Some(AuxiliaryMode::Auto) && profile.draft.is_none();
    if !vision && !acceleration { return; }
    let Ok(recommendation) = downloads::auxiliaries::profile_for_model(source, model, models) else { return; };
    if vision {
        if recommendation["visionEnabledByDefault"] == true {
            if let Some(path) = recommendation["vision"]["localPath"].as_str() {
                profile.projector_path = Some(path.into());
            }
        }
    }
    if acceleration {
        let choice = &recommendation["acceleration"];
        let kind = choice["kind"].as_str();
        let embedded = choice["embedded"] == true;
        let path = choice["localPath"].as_str();
        let enabled = recommendation["accelerationEnabledByDefault"] == true;
        if enabled && kind.is_some() && (embedded || path.is_some()) {
            let spec_type = kind.unwrap();
            let model_path = if embedded { "" } else { path.unwrap() };
            if !profile.draft.as_ref().is_some_and(|draft| draft.spec_type == spec_type && draft.model_path == model_path && draft.embedded == embedded) {
                profile.draft = Some(DraftProfile { spec_type: spec_type.into(), model_path: model_path.into(), embedded, ..Default::default() });
            }
        }
    }
}

/// A stale settings draft cannot remove an automatically discovered model or
/// demote its default. Model deletion uses its own coordinated file transaction.
pub(crate) fn preserve_defaults(previous: &Settings, next: &mut Settings) {
    let indices: HashMap<_, _> = next.model_profiles.iter().enumerate().map(|(index, profile)| (profile.id.clone(), index)).collect();
    for profile in previous.model_profiles.iter().filter(|profile| profile.is_default) {
        if let Some(saved) = indices.get(&profile.id).and_then(|index| next.model_profiles.get_mut(*index)) {
            saved.is_default = true;
            saved.model_path = profile.model_path.clone();
            saved.discovery_directory = profile.discovery_directory.clone();
        } else {
            next.model_profiles.push(profile.clone());
        }
    }
    let indices: HashMap<_, _> = next.image_profiles.iter().enumerate().map(|(index, profile)| (profile.id.clone(), index)).collect();
    for profile in previous.image_profiles.iter().filter(|profile| profile.is_default) {
        if let Some(saved) = indices.get(&profile.id).and_then(|index| next.image_profiles.get_mut(*index)) {
            saved.is_default = true;
            saved.image_model_id = profile.image_model_id.clone();
        } else {
            next.image_profiles.push(profile.clone());
        }
    }
}

/// Newly downloaded auxiliaries can wait for their model's current request;
/// unrelated defaults must still become available in the same scan.
pub(crate) fn defer_busy_auxiliaries(previous: &Settings, next: &mut Settings, activity: &serde_json::Value) -> bool {
    let blocked: HashSet<_> = ["busyAliases", "transitioningAliases"].into_iter()
        .flat_map(|key| activity[key].as_array().into_iter().flatten().filter_map(|alias| alias.as_str())).collect();
    let unknown = activity["unknownActivity"] == true || activity["catalogUpdating"] == true;
    let indices: HashMap<_, _> = previous.model_profiles.iter().map(|profile| (profile.id.as_str(), profile)).collect();
    let mut deferred = false;
    for profile in &mut next.model_profiles {
        if !unknown && !blocked.contains(profile.api_alias.as_str()) { continue; }
        if let Some(old) = indices.get(profile.id.as_str()) {
            if profile.projector_path != old.projector_path || profile.draft != old.draft {
                profile.projector_path = old.projector_path.clone();
                profile.draft = old.draft.clone();
                deferred = true;
            }
        }
    }
    deferred
}

pub(crate) fn reconcile(settings: &Settings, models: &[LocalModel], images: &[downloads::images::ImageCatalogEntry], source: &Downloads) -> (Settings, Vec<String>) {
    let mut next = settings.clone();
    let mut aliases: HashSet<_> = next.model_profiles.iter().map(|profile| profile.api_alias.clone())
        .chain(next.image_profiles.iter().map(|profile| profile.api_alias.clone())).collect();
    let mut defaults = next.model_profiles.iter().filter(|profile| profile.is_default).count()
        + next.image_profiles.iter().filter(|profile| profile.is_default).count();
    let mut omitted = false;
    let mut grouped: HashMap<PathBuf, Vec<usize>> = HashMap::new();
    for (index, profile) in next.model_profiles.iter().enumerate() {
        grouped.entry(path_identity(&profile.model_path)).or_default().push(index);
    }
    for model in models.iter().filter(|model| model.role == ModelRole::Primary && !model.auxiliary
        && model.error.is_none() && model.compatibility_error.is_none() && model.tensor_info_complete && model.tensor_count > 0
        && Path::new(&model.path).is_file()) {
        let identity = path_identity(&model.path);
        let matching = grouped.get(&identity).map(Vec::as_slice).unwrap_or_default();
        if let Some(index) = matching.iter().copied().find(|index| next.model_profiles[*index].is_default).or_else(|| matching.first().copied()) {
            let profile = &mut next.model_profiles[index];
            profile.discovery_directory = Some(model.source_directory.clone());
            if !profile.is_default {
                if defaults >= settings::MAX_DEFAULT_CONFIGURATIONS { omitted = true; continue; }
                profile.is_default = true;
                defaults += 1;
                // Older configurations retain exactly the auxiliary policy the
                // user had selected; promotion is only an identity marker.
            } else {
                pairings(profile, source, model, models);
            }
            continue;
        }
        if defaults >= settings::MAX_DEFAULT_CONFIGURATIONS { omitted = true; continue; }
        let mut profile = ModelProfile { id: uuid::Uuid::new_v4().to_string(), is_default: true,
            api_alias: alias(&model.id, &mut aliases), name: display_name(&model.name), model_path: model.path.clone(),
            discovery_directory: Some(model.source_directory.clone()),
            vision_mode: Some(AuxiliaryMode::Auto), acceleration_mode: Some(AuxiliaryMode::Auto), ..Default::default() };
        pairings(&mut profile, source, model, models);
        grouped.entry(identity).or_default().push(next.model_profiles.len());
        next.model_profiles.push(profile);
        defaults += 1;
    }
    let mut grouped: HashMap<String, Vec<usize>> = HashMap::new();
    for (index, profile) in next.image_profiles.iter().enumerate() { grouped.entry(profile.image_model_id.clone()).or_default().push(index); }
    for (id, name) in images.iter().filter_map(|image| image.configuration_source()) {
        let matching = grouped.get(id).map(Vec::as_slice).unwrap_or_default();
        if matching.iter().any(|index| next.image_profiles[*index].is_default) { continue; }
        if defaults >= settings::MAX_DEFAULT_CONFIGURATIONS { omitted = true; continue; }
        if let Some(index) = matching.first() {
            next.image_profiles[*index].is_default = true;
        } else {
            next.image_profiles.push(ImageProfile { id: uuid::Uuid::new_v4().to_string(), is_default: true,
                image_size: None, api_alias: alias(&format!("image-{}", &id[..16]), &mut aliases), name: display_name(name), image_model_id: id.into(), enabled: true });
            grouped.entry(id.into()).or_default().push(next.image_profiles.len() - 1);
        }
        defaults += 1;
    }
    (next, if omitted { vec!["The library contains more than 10,000 models; choose narrower model folders to configure the remaining models".into()] } else { vec![] })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!("hstudio-configurations-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&root).unwrap();
            Self(root)
        }
        fn model(&self, name: &str) -> LocalModel {
            let path = self.0.join(format!("{name}.gguf"));
            std::fs::write(&path, b"fixture").unwrap();
            serde_json::from_value(json!({"id":name,"name":name,"path":path,"sizeBytes":7,
                "quantization":null,"architecture":"llama","contextLength":8192,"parameterCount":null,
                "isAuxiliary":false,"role":"primary","roleSource":"tensor-layout","tensorCount":1,
                "tensorInfoComplete":true,"compatibilityError":null,"split":false,"exposed":false,
                "sourceDirectory":self.0,"error":null,"modifiedAt":null})).unwrap()
        }
    }
    impl Drop for Fixture { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); } }

    #[test]
    fn defaults_are_idempotent_and_only_complete_primary_models_are_promoted() {
        let fixture = Fixture::new();
        let primary = fixture.model("primary");
        let mut auxiliary = fixture.model("projector"); auxiliary.role = ModelRole::Projector; auxiliary.auxiliary = true;
        let mut unknown = fixture.model("unknown"); unknown.role = ModelRole::Unknown;
        let mut incomplete = fixture.model("incomplete"); incomplete.tensor_info_complete = false;
        let mut broken = fixture.model("broken"); broken.error = Some("Missing shard".into());
        let files = vec![primary, auxiliary, unknown, incomplete, broken];
        let (first, warnings) = reconcile(&Settings::default(), &files, &[], &Downloads::default());
        assert!(warnings.is_empty());
        assert_eq!(first.model_profiles.len(), 1);
        let default = &first.model_profiles[0];
        assert!(default.is_default && default.enabled);
        assert_eq!(default.context_size, None);
        assert_eq!(default.gpu_layers, None);
        assert_eq!(default.temperature, None);
        assert_eq!(default.api_alias, "primary");
        assert_eq!(reconcile(&first, &files, &[], &Downloads::default()).0, first);
    }

    #[test]
    fn promotion_preserves_existing_identity_visibility_and_overrides_and_does_not_recreate_variants() {
        let fixture = Fixture::new();
        let model = fixture.model("existing");
        let config = ModelProfile { id: "saved-id".into(), api_alias: "public-contract".into(), model_path: model.path.clone(),
            enabled: false, context_size: Some(32768), temperature: Some(0.7), vision_mode: Some(AuxiliaryMode::Off), ..Default::default() };
        let variant = ModelProfile { id: "variant".into(), api_alias: "variant".into(), ..config.clone() };
        let saved = Settings { model_profiles: vec![config.clone(), variant], ..Default::default() };
        let (mut next, _) = reconcile(&saved, std::slice::from_ref(&model), &[], &Downloads::default());
        assert_eq!(next.model_profiles[0], ModelProfile { is_default: true, discovery_directory: Some(model.source_directory.clone()), ..config });
        assert!(!next.model_profiles[1].is_default);
        next.model_profiles.pop();
        assert_eq!(reconcile(&next, &[model], &[], &Downloads::default()).0, next);
    }

    #[test]
    fn stale_settings_drafts_keep_new_defaults_without_reintroducing_removed_variants() {
        let fixture = Fixture::new();
        let model = fixture.model("new");
        let stale = Settings::default();
        let (mut previous, _) = reconcile(&stale, &[model], &[], &Downloads::default());
        previous.model_profiles.push(ModelProfile { id: "variant".into(), api_alias: "variant".into(), ..previous.model_profiles[0].clone() });
        previous.model_profiles[1].is_default = false;
        let mut next = stale;
        preserve_defaults(&previous, &mut next);
        assert_eq!(next.model_profiles, previous.model_profiles[..1]);
        next.model_profiles[0].is_default = false;
        next.model_profiles[0].model_path = "/another-model.gguf".into();
        preserve_defaults(&previous, &mut next);
        assert_eq!(next.model_profiles, previous.model_profiles[..1]);
    }

    #[test]
    fn automatic_aliases_do_not_reuse_an_existing_public_contract() {
        let fixture = Fixture::new();
        let model = fixture.model("conflict");
        let saved = Settings { model_profiles: vec![ModelProfile { id: "other".into(), api_alias: model.id.clone(), model_path: fixture.0.join("missing.gguf").to_string_lossy().into_owned(), ..Default::default() }], ..Default::default() };
        let (next, _) = reconcile(&saved, &[model], &[], &Downloads::default());
        assert_eq!(next.model_profiles[0].api_alias, "conflict");
        assert_eq!(next.model_profiles[1].api_alias, "conflict-2");
        next.validate().unwrap();
    }

    #[test]
    fn busy_auxiliary_updates_are_deferred_without_discarding_unrelated_new_models() {
        let fixture = Fixture::new();
        let busy = fixture.model("busy");
        let another = fixture.model("another");
        let (previous, _) = reconcile(&Settings::default(), std::slice::from_ref(&busy), &[], &Downloads::default());
        let (mut next, _) = reconcile(&previous, &[busy, another], &[], &Downloads::default());
        next.model_profiles[0].projector_path = Some("/new-projector.gguf".into());
        let activity = json!({"busyAliases":["busy"],"transitioningAliases":[]});
        assert!(defer_busy_auxiliaries(&previous, &mut next, &activity));
        assert_eq!(next.model_profiles[0], previous.model_profiles[0]);
        assert_eq!(next.model_profiles.len(), 2);
        next.model_profiles[0].projector_path = Some("/new-projector.gguf".into());
        assert!(!defer_busy_auxiliaries(&previous, &mut next, &json!({"busyAliases":[],"transitioningAliases":[]})));
        assert!(next.model_profiles[0].projector_path.is_some());
    }

    #[cfg(unix)]
    #[test]
    fn authoritative_grouping_includes_variants_using_symlink_paths() {
        let fixture = Fixture::new();
        let model = fixture.model("real");
        let linked = fixture.0.join("linked.gguf");
        std::os::unix::fs::symlink(&model.path, &linked).unwrap();
        let (mut settings, _) = reconcile(&Settings::default(), std::slice::from_ref(&model), &[], &Downloads::default());
        let default_id = settings.model_profiles[0].id.clone();
        settings.model_profiles.push(ModelProfile { id: "variant".into(), api_alias: "variant".into(), model_path: linked.to_string_lossy().into(), ..Default::default() });
        let mut models = vec![model];
        annotate_library(&settings, &mut models);
        assert_eq!(models[0].default_configuration_id.as_deref(), Some(default_id.as_str()));
        assert_eq!(models[0].configuration_ids, vec![default_id, "variant".into()]);
    }

    #[cfg(unix)]
    #[test]
    fn explicit_folder_removal_suspends_managed_defaults_and_variants_without_losing_settings() {
        let fixture = Fixture::new();
        let mut model = fixture.model("outside-import-root");
        let imported = fixture.0.join("imports");
        std::fs::create_dir(&imported).unwrap();
        std::os::unix::fs::symlink(&model.path, imported.join("weights.gguf")).unwrap();
        model.source_directory = imported.to_string_lossy().into();
        let settings = Settings { model_directories: vec![model.source_directory.clone()], ..Default::default() };
        let (mut managed, _) = reconcile(&settings, &[model], &[], &Downloads::default());
        managed.model_profiles.push(ModelProfile { id:"variant".into(),api_alias:"variant".into(),is_default:false, ..managed.model_profiles[0].clone() });
        assert!(managed.model_profiles.iter().all(|profile| discovery_available(&managed, profile)));
        let mut removed = managed.clone();
        removed.model_directories.clear();
        assert!(removed.model_profiles.iter().all(|profile| !discovery_available(&removed, profile)));
        removed.model_directories = managed.model_directories.clone();
        assert_eq!(removed.model_profiles, managed.model_profiles);
        assert!(removed.model_profiles.iter().all(|profile| discovery_available(&removed, profile)));
        std::fs::remove_dir_all(imported).unwrap();
        assert!(removed.model_profiles.iter().all(|profile| !discovery_available(&removed, profile)));
    }

    #[test]
    fn editor_intent_updates_only_one_configuration_and_retains_new_discovery_and_preferences() {
        let fixture = Fixture::new();
        let first = fixture.model("first");
        let second = fixture.model("second");
        let (mut old, _) = reconcile(&Settings::default(), &[first], &[], &Downloads::default());
        let (mut current, _) = reconcile(&old, &[second], &[], &Downloads::default());
        current.context_size = 32768;
        current.model_profiles[1].projector_path = Some("/new-projector.gguf".into());
        old.model_profiles[0].name = "Edited first".into();
        let next = configuration_change(&current, &old, &old.model_profiles[0].id).unwrap();
        assert_eq!(next.context_size, current.context_size);
        assert_eq!(next.model_profiles[0].name, "Edited first");
        assert_eq!(next.model_profiles[1], current.model_profiles[1]);
    }

    #[tokio::test]
    async fn image_defaults_use_verified_complete_installs_and_preserve_disabled_existing_configs() {
        let fixture = Fixture::new();
        let model = crate::image_generation::fake_model(&fixture.0.join("runtime"));
        let folder = fixture.0.join("images");
        let id = downloads::images::test_image_install(&folder, &model.weights).await;
        let settings = Settings { model_directories: vec![folder.to_string_lossy().into()], download_directory: folder.to_string_lossy().into(), ..Default::default() };
        let images = downloads::images::library_installed(&settings);
        let (mut first, _) = reconcile(&settings, &[], &images, &Downloads::default());
        assert_eq!(first.image_profiles.len(), 1);
        assert_eq!(first.image_profiles[0].image_model_id, id);
        first.image_profiles[0].enabled = false;
        first.image_profiles[0].image_size = Some(crate::settings::ImageSize {width:512,height:384});
        let second = reconcile(&first, &[], &images, &Downloads::default()).0;
        assert_eq!(first, second);
        assert!(first.image_profiles[0].is_default);
        {
            let staged = downloads::images::StagedModelRemoval::prepare(&first, &id).unwrap();
            assert!(downloads::images::library_installed(&first).is_empty());
            drop(staged);
        }
        assert!(downloads::images::library_resolve(&first, &id).is_ok(), "Uncommitted file transactions restore the published package");
    }
}
