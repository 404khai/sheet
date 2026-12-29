//! Generate editable constructors from validated values. No source text from
//! the design or the importer is interpolated into the TypeScript module.

use super::{ATTRIBUTE, LightKind, Material, Scene, Transform};
use crate::Document;
use std::fmt::Write;

const START: &str = r#"import * as THREE from 'three'

export function createScene(aspect = 1) {
  const scene = new THREE.Scene()
  const spins: Array<(t: number) => void> = []
  function update(seconds: number) {
    for (const rotate of spins) rotate(seconds)
  }
"#;

const SPIN: &str = r#"  function spin(object: THREE.Object3D, x: number, y: number, z: number) {
    const base = object.quaternion.clone()
    const angles = new THREE.Euler()
    spins.push(t => object.quaternion.setFromEuler(angles.set(x*t, y*t, z*t)).premultiply(base))
  }
"#;

impl Document {
    /// Resolve exactly one visible, validated scene without generating its source.
    pub fn three_scene(&self, root: Option<&str>) -> Result<Scene, String> {
        let index = self.index();
        let roots = match root {
            Some(id) if !self.nodes.contains_key(id) => return Err("Choose an existing scene or frame.".into()),
            Some(id) => vec![id.to_owned()],
            None => self.visible_roots(&None),
        };
        let mut scenes = roots
            .iter()
            .flat_map(|id| std::iter::once(id.clone()).chain(self.descendants(&index, id)))
            .filter(|id| self.hidden_by(id).is_none())
            .filter_map(|id| self.element(&id)?.attributes.get(ATTRIBUTE));
        let data = scenes.next().ok_or("Select a Three.js layer or a frame containing one.")?;
        if scenes.next().is_some() {
            return Err("Select one Three.js scene to export at a time.".into());
        }
        Scene::parse(data)
    }

    pub fn to_three(&self, root: Option<&str>) -> Result<String, String> {
        self.three_scene(root)?.typescript().map_err(|e| e.to_string())
    }
}

fn write_transform(out: &mut String, name: &str, t: Transform) -> std::fmt::Result {
    if t.position != [0.; 3] {
        writeln!(out, "  {name}.position.fromArray({:?})", t.position)?;
    }
    if t.rotation != [0., 0., 0., 1.] {
        writeln!(out, "  {name}.quaternion.fromArray({:?})", t.rotation)?;
    }
    if t.scale != [1.; 3] {
        writeln!(out, "  {name}.scale.fromArray({:?})", t.scale)?;
    }
    if t.spin != [0.; 3] {
        let [x, y, z] = t.spin;
        writeln!(out, "  spin({name}, {x}, {y}, {z})")?;
    }
    Ok(())
}

impl Scene {
    fn typescript(&self) -> Result<String, std::fmt::Error> {
        let mut out = START.to_owned();
        if self.animated() {
            out.push_str(SPIN);
        }
        let c = &self.camera;
        writeln!(out, "  const camera = new THREE.PerspectiveCamera({}, aspect, {}, {})", c.fov, c.near, c.far)?;
        writeln!(out, "  camera.position.fromArray({:?})", c.position)?;
        writeln!(out, "  camera.quaternion.fromArray({:?})", c.rotation)?;
        if let Some(color) = self.background {
            writeln!(out, "  scene.background = new THREE.Color(0x{color:06x})")?;
        }
        for (i, l) in self.lights.iter().enumerate() {
            let extra =
                if matches!(l.kind, LightKind::PointLight) { format!(", {}, {}", l.distance, l.decay) } else { String::new() };
            writeln!(out, "  const light{i} = new THREE.{:?}(0x{:06x}, {}{extra})", l.kind, l.color, l.intensity)?;
            writeln!(out, "  light{i}.position.fromArray({:?})", l.position)?;
            writeln!(out, "  scene.add(light{i})")?;
        }
        // Keep world-space lights outside the group that transforms the meshes.
        let root = if let Some(t) = self.root {
            writeln!(out, "  const root = new THREE.Group()")?;
            write_transform(&mut out, "root", t)?;
            writeln!(out, "  scene.add(root)")?;
            "root"
        } else {
            "scene"
        };
        for (i, o) in self.objects.iter().enumerate() {
            let name = format!("object{i}");
            if let Some(m) = &o.mesh {
                let geometry = serde_json::to_value(m.geometry).map_err(|_| std::fmt::Error)?;
                let (kind, args) = geometry.as_object().and_then(|v| v.iter().next()).ok_or(std::fmt::Error)?;
                let args = args
                    .as_array()
                    .ok_or(std::fmt::Error)?
                    .iter()
                    .map(|n| match n.as_f64() {
                        Some(v) => (v as f32).to_string(),
                        None => n.to_string(),
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                writeln!(out, "\n  const {name} = new THREE.Mesh(\n    new THREE.{kind}({args}),")?;
                writeln!(out, "    new THREE.{:?}({{", m.material)?;
                if m.material != Material::MeshNormalMaterial {
                    writeln!(out, "      color: 0x{:06x},", m.color)?;
                }
                if m.material == Material::MeshStandardMaterial {
                    writeln!(out, "      roughness: {}, metalness: {},", m.roughness, m.metalness)?;
                    let [r, g, b] = m.emissive;
                    if m.emissive != [0.; 3] {
                        writeln!(out, "      emissive: new THREE.Color({r}, {g}, {b}),")?;
                    }
                }
                if m.flat && m.material != Material::MeshBasicMaterial {
                    writeln!(out, "      flatShading: true,")?;
                }
                if m.double {
                    writeln!(out, "      side: THREE.DoubleSide,")?;
                }
                if m.wireframe {
                    writeln!(out, "      wireframe: true,")?;
                }
                writeln!(out, "    }})\n  )")?;
            } else {
                writeln!(out, "\n  const {name} = new THREE.Group()")?;
            }
            write_transform(&mut out, &name, o.transform())?;
            let parent = o.parent.map_or_else(|| root.to_owned(), |p| format!("object{p}"));
            writeln!(out, "  {parent}.add({name})")?;
        }
        out.push_str(include_str!("mount.ts"));
        Ok(out)
    }
}
