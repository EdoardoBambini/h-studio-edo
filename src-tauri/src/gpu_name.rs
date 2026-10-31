//! Linux adapter names from local driver/udev/PCI data, never DRM card indices.
use std::{collections::HashMap, fs, path::Path, sync::OnceLock};

fn nonempty(value: &str) -> Option<String> {
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_owned())
}
fn udev_model(text: &str) -> Option<String> {
    text.lines().find_map(|line| {
        line.strip_prefix("E:ID_MODEL_FROM_DATABASE=")
            .and_then(nonempty)
    })
}
fn pci_models(text: &str) -> HashMap<(u16, u16), String> {
    let mut vendor = None;
    let mut names = HashMap::new();
    for line in text.lines() {
        if line.starts_with('#') || line.trim().is_empty() {
            continue;
        }
        if !line.starts_with(char::is_whitespace) {
            vendor = line.get(..4).and_then(|s| u16::from_str_radix(s, 16).ok());
        } else if line.starts_with('\t') && !line.starts_with("\t\t") {
            if let Some(vendor) = vendor {
                if let Some((id, name)) = line.trim().split_once(char::is_whitespace) {
                    if let (Ok(id), Some(name)) = (u16::from_str_radix(id, 16), nonempty(name)) {
                        names.insert((vendor, id), name);
                    }
                }
            }
        }
    }
    names
}
fn id(device: &Path, field: &str) -> Option<u16> {
    let text = fs::read_to_string(device.join(field)).ok()?;
    u16::from_str_radix(text.trim().trim_start_matches("0x"), 16).ok()
}
pub fn resolve(device: &Path) -> String {
    resolve_with(device, Path::new("/run/udev/data"), || {
        static DATABASE: OnceLock<HashMap<(u16, u16), String>> = OnceLock::new();
        DATABASE
            .get_or_init(|| {
                [
                    "/usr/share/hwdata/pci.ids",
                    "/usr/share/misc/pci.ids",
                    "/usr/share/pci.ids",
                ]
                .iter()
                .find_map(|path| fs::read_to_string(path).ok())
                .map(|text| pci_models(&text))
                .unwrap_or_default()
            })
            .get(&(id(device, "vendor")?, id(device, "device")?))
            .cloned()
    })
}
fn resolve_with(device: &Path, udev: &Path, database: impl FnOnce() -> Option<String>) -> String {
    if let Some(name) = fs::read_to_string(device.join("product_name"))
        .ok()
        .and_then(|s| nonempty(&s))
    {
        return name;
    }
    if let Some(slot) = device.file_name().and_then(|s| s.to_str()) {
        if let Some(name) = fs::read_to_string(udev.join(format!("+pci:{slot}")))
            .ok()
            .and_then(|s| udev_model(&s))
        {
            return name;
        }
    }
    if let Some(name) = database() {
        return name;
    }
    match (id(device, "vendor"), id(device, "device")) {
        (Some(vendor), Some(model)) => format!("GPU ({vendor:04x}:{model:04x})"),
        _ => "GPU".into(),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn database_ignores_subsystems_classes_and_other_vendors() {
        let names = pci_models("1002  AMD\n\t73bf  Navi 21 [Radeon RX 6800/6800 XT]\n\t\tabcd 1234 Example RX 6800 XT\n10de NVIDIA\n\t2684  GeForce RTX 4090\nC 03 Display\n\t00 VGA\n");
        assert_eq!(
            names[&(0x1002, 0x73bf)],
            "Navi 21 [Radeon RX 6800/6800 XT]"
        );
        assert_eq!(names[&(0x10de, 0x2684)], "GeForce RTX 4090");
        assert_eq!(names.len(), 2);
    }
    // Linux sysfs/udev fixture names contain colons, which NTFS rejects.
    #[cfg(unix)]
    #[test]
    fn driver_udev_database_and_unknown_fallback_preserve_identity() {
        let base = std::env::temp_dir().join(format!("h-studio-name-{}", uuid::Uuid::new_v4()));
        let device = base.join("0000:07:00.0");
        let udev = base.join("udev");
        fs::create_dir_all(&device).unwrap();
        fs::create_dir_all(&udev).unwrap();
        fs::write(device.join("vendor"), "0x1002").unwrap();
        fs::write(device.join("device"), "0x73bf").unwrap();
        assert_eq!(resolve_with(&device, &udev, || None), "GPU (1002:73bf)");
        assert_eq!(
            resolve_with(&device, &udev, || Some("PCI model".into())),
            "PCI model"
        );
        fs::write(
            udev.join("+pci:0000:07:00.0"),
            "E:ID_MODEL_FROM_DATABASE=Navi 21 [Radeon RX 6800/6800 XT] (Example RX 6800 XT)\n",
        )
        .unwrap();
        assert!(resolve_with(&device, &udev, || None).ends_with("(Example RX 6800 XT)"));
        fs::write(device.join("product_name"), " Driver GPU \n").unwrap();
        assert_eq!(resolve_with(&device, &udev, || None), "Driver GPU");
        fs::remove_dir_all(base).unwrap();
    }
    #[test]
    fn local_resolver_handles_missing_hardware_without_a_card_index() {
        assert_eq!(resolve(Path::new("/nonexistent-h-studio-gpu")), "GPU");
    }
}
