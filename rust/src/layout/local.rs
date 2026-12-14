//! Private editor preferences preserve dormant bindings and analog tuning.
//! Only the portable layout writer may export controls for another user.
use super::*;
use crate::analog::Tuning;

type Entries = BTreeMap<String, BindingFile>;
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Preferences {
    version: u8,
    tuning: Tuning,
    base: Entries,
    sets: Vec<Set>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Set {
    name: String,
    hold: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    second: Option<String>,
    toggle: bool,
    delay: u16,
    changes: Entries,
}
fn encode(values: impl Iterator<Item = Option<Binding>>) -> Result<Entries, String> {
    values
        .enumerate()
        .filter_map(|(i, b)| b.map(|b| binding_to_file(b).map(|f| (INPUTS[i].to_owned(), f))))
        .collect()
}
fn decode(entries: Entries, mut set: impl FnMut(usize, Binding)) -> Result<(), String> {
    for (name, value) in entries {
        let id = input_index(&name).ok_or("Unknown input in local settings")?;
        set(id, binding_from_file(&name, value)?);
    }
    Ok(())
}
impl Layout {
    fn encode_preferences(&self, tuning: &Tuning) -> Result<Preferences, String> {
        if !tuning.valid() {
            return Err("Invalid analog settings".into());
        }
        let sets = self
            .layers
            .iter()
            .map(|l| {
                Ok(Set {
                    name: l.name.clone(),
                    hold: INPUTS[l.source].to_owned(),
                    second: l.second.map(|n| INPUTS[n].to_owned()),
                    toggle: l.toggle,
                    delay: l.hold_ms,
                    changes: encode(l.overrides.iter().copied())?,
                })
            })
            .collect::<Result<_, String>>()?;
        Ok(Preferences {
            version: 1,
            tuning: tuning.clone(),
            base: encode(self.base.iter().copied().map(Some))?,
            sets,
        })
    }
    pub fn save_preferences(&self, tuning: &Tuning, path: &Path) -> Result<(), String> {
        let prefs = self.encode_preferences(tuning)?;
        let bytes = serde_json::to_vec(&prefs).map_err(|e| e.to_string())?;
        if bytes.len() as u64 > MAX_FILE_BYTES {
            return Err("Too many controls to save.".into());
        }
        let dir = path.parent().ok_or("Missing settings folder")?;
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let mut tmp = NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
        tmp.write_all(&bytes)
            .and_then(|_| tmp.as_file().sync_all())
            .map_err(|e| e.to_string())?;
        tmp.persist(path).map_err(|e| e.to_string())?;
        Ok(())
    }
    pub fn preferences(path: &Path) -> Result<(Layout, Tuning), String> {
        if !path.try_exists().map_err(|e| e.to_string())? {
            return Ok((Layout::default(), Tuning::default()));
        }
        let mut bytes = Vec::new();
        platform::open_regular_read(path)?
            .take(MAX_FILE_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() as u64 > MAX_FILE_BYTES {
            return Err("Local settings too large".into());
        }
        check_json_complexity(&bytes)?;
        let p: Preferences = serde_json::from_slice(&bytes)
            .map_err(|e| format!("Could not read local settings. {e}"))?;
        Self::decode_preferences(p)
    }

    fn decode_preferences(p: Preferences) -> Result<(Layout, Tuning), String> {
        if p.version != 1 || !p.tuning.valid() {
            return Err("Unsupported local settings".into());
        }
        let mut layout = Layout::default();
        for layer in p.sets {
            let source = input_index(&layer.hold).ok_or("Unknown switch button")?;
            let second = layer
                .second
                .as_deref()
                .map(|s| input_index(s).ok_or("Unknown second button"))
                .transpose()?;
            let n = layout.configure_set(
                None,
                &layer.name,
                Shortcut {
                    source,
                    second,
                    toggle: layer.toggle,
                    hold_ms: layer.delay,
                },
            )?;
            decode(layer.changes, |i, b| {
                layout.layers[n - 1].overrides[i] = Some(b)
            })?;
        }
        decode(p.base, |i, b| layout.base[i] = b)?;
        Ok((layout, p.tuning))
    }
}
impl Serialize for crate::profiles::Profile {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.layout
            .encode_preferences(&self.tuning)
            .map_err(serde::ser::Error::custom)?
            .serialize(serializer)
    }
}
impl<'de> Deserialize<'de> for crate::profiles::Profile {
    fn deserialize<D: serde::Deserializer<'de>>(de: D) -> Result<Self, D::Error> {
        let p = Preferences::deserialize(de)?;
        let (layout, tuning) = Layout::decode_preferences(p).map_err(serde::de::Error::custom)?;
        Ok(Self { layout, tuning })
    }
}

#[test]
fn local_switch_removal_restores_mapping_after_reopen() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("preferences.json");
    let mut layout = Layout::default();
    let b = Binding {
        output: 2,
        ..Default::default()
    };
    layout.set_binding(0, 8, b);
    layout.add_layer("Alternate", 8, false, 0).unwrap();
    let tuning = Tuning {
        deadzone: 16,
        ..Default::default()
    };
    layout.save_preferences(&tuning, &path).unwrap();
    let (mut loaded, settings) = Layout::preferences(&path).unwrap();
    assert_eq!(settings, tuning);
    assert_eq!(loaded.binding(0, 8).output, 0);
    loaded.remove_layer(1);
    assert_eq!(loaded.binding(0, 8).output, 2);
}
