//! 8. Master Components & Live Variants:
//! Master component symbol table (`ComponentRegistry`) with variant axes
//! (e.g. `size=lg, state=hover`), instant propagation to all instances, and per-instance
//! text/fill/visibility overrides.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::geom2d::{Rect2D, Vec2D};

/// One visual sub-node inside a Master Component.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ComponentNode {
    pub id: String,
    pub name: String,
    pub bounds: Rect2D,
    pub fill_hex: Option<String>,
    pub stroke_hex: Option<String>,
    pub text: Option<String>,
    pub visible: bool,
}

/// Partial property patch applied by a Variant or an Instance override.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct NodePatch {
    pub bounds: Option<Rect2D>,
    pub fill_hex: Option<String>,
    pub stroke_hex: Option<String>,
    pub text: Option<String>,
    pub visible: Option<bool>,
}

impl NodePatch {
    fn apply_to(&self, node: &mut ComponentNode) {
        if let Some(b) = self.bounds {
            node.bounds = b;
        }
        if let Some(ref fill) = self.fill_hex {
            node.fill_hex = Some(fill.clone());
        }
        if let Some(ref stroke) = self.stroke_hex {
            node.stroke_hex = Some(stroke.clone());
        }
        if let Some(ref txt) = self.text {
            node.text = Some(txt.clone());
        }
        if let Some(vis) = self.visible {
            node.visible = vis;
        }
    }
}

/// Variant rule matching a combination of axis key-values (e.g. `{"size": "lg", "state": "hover"}`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ComponentVariant {
    pub axes: BTreeMap<String, String>,
    /// Per-node patches indexed by `ComponentNode::id`.
    pub node_patches: BTreeMap<String, NodePatch>,
}

/// Master component definition stored in `ComponentRegistry`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MasterComponent {
    pub id: String,
    pub name: String,
    pub revision: u64,
    pub base_nodes: Vec<ComponentNode>,
    pub variants: Vec<ComponentVariant>,
}

/// Placed instance of a master component with chosen variant axes and per-node overrides.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ComponentInstance {
    pub id: String,
    pub master_id: String,
    pub position: Vec2D,
    pub scale: Vec2D,
    pub variant: BTreeMap<String, String>,
    /// Per-node overrides indexed by `ComponentNode::id` (preserved across master updates).
    pub overrides: BTreeMap<String, NodePatch>,
}

/// Flattened, resolved instance ready for canvas rendering or document emission.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ResolvedInstance {
    pub instance_id: String,
    pub master_id: String,
    pub master_revision: u64,
    pub matched_variants: usize,
    pub nodes: Vec<ComponentNode>,
}

/// Symbol table managing Master Components, Variants, and Live Instances.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ComponentRegistry {
    pub masters: BTreeMap<String, MasterComponent>,
    pub instances: BTreeMap<String, ComponentInstance>,
}

impl ComponentRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Insert or replace a Master Component, bumping its revision when updating.
    pub fn register_master(&mut self, mut master: MasterComponent) -> u64 {
        let next_rev = self.masters.get(&master.id).map_or(1, |m| m.revision.saturating_add(1));
        master.revision = next_rev;
        self.masters.insert(master.id.clone(), master);
        next_rev
    }

    /// Update a node inside a Master Component and bump its revision for instant propagation.
    pub fn patch_master_node(&mut self, master_id: &str, node_id: &str, patch: &NodePatch) -> Result<u64, String> {
        let master = self
            .masters
            .get_mut(master_id)
            .ok_or_else(|| format!("unknown master component `{master_id}`"))?;
        let node = master
            .base_nodes
            .iter_mut()
            .find(|n| n.id == node_id)
            .ok_or_else(|| format!("node `{node_id}` not found in master `{master_id}`"))?;
        patch.apply_to(node);
        master.revision = master.revision.saturating_add(1);
        Ok(master.revision)
    }

    /// Add or replace a variant rule on a Master Component.
    pub fn upsert_variant(&mut self, master_id: &str, variant: ComponentVariant) -> Result<u64, String> {
        let master = self
            .masters
            .get_mut(master_id)
            .ok_or_else(|| format!("unknown master component `{master_id}`"))?;
        if let Some(existing) = master.variants.iter_mut().find(|v| v.axes == variant.axes) {
            *existing = variant;
        } else {
            master.variants.push(variant);
        }
        master.revision = master.revision.saturating_add(1);
        Ok(master.revision)
    }

    /// Create and register a new live instance referencing `master_id`.
    pub fn create_instance(&mut self, instance: ComponentInstance) -> Result<(), String> {
        if !self.masters.contains_key(&instance.master_id) {
            return Err(format!("cannot instantiate unknown master `{}`", instance.master_id));
        }
        self.instances.insert(instance.id.clone(), instance);
        Ok(())
    }

    /// Apply a per-node override on an existing instance (kept intact when master changes).
    pub fn set_instance_override(&mut self, instance_id: &str, node_id: impl Into<String>, patch: NodePatch) -> Result<(), String> {
        let inst = self
            .instances
            .get_mut(instance_id)
            .ok_or_else(|| format!("unknown component instance `{instance_id}`"))?;
        inst.overrides.insert(node_id.into(), patch);
        Ok(())
    }

    /// Switch variant axes on an existing instance.
    pub fn set_instance_variant(&mut self, instance_id: &str, axes: BTreeMap<String, String>) -> Result<(), String> {
        let inst = self
            .instances
            .get_mut(instance_id)
            .ok_or_else(|| format!("unknown component instance `{instance_id}`"))?;
        inst.variant = axes;
        Ok(())
    }

    /// Resolve a single instance by layering: Master base -> matching Variants -> Instance overrides -> Instance transform.
    pub fn resolve_instance(&self, instance_id: &str) -> Option<ResolvedInstance> {
        let inst = self.instances.get(instance_id)?;
        let master = self.masters.get(&inst.master_id)?;

        // Match variants whose axes are a subset of the instance's chosen axes, ordered by specificity.
        let mut matching: Vec<&ComponentVariant> = master
            .variants
            .iter()
            .filter(|v| v.axes.iter().all(|(k, val)| inst.variant.get(k) == Some(val)))
            .collect();
        matching.sort_by_key(|v| v.axes.len());

        let sx = if inst.scale.x.is_finite() && inst.scale.x.abs() > 1e-6 { inst.scale.x } else { 1.0 };
        let sy = if inst.scale.y.is_finite() && inst.scale.y.abs() > 1e-6 { inst.scale.y } else { 1.0 };

        let mut nodes = Vec::with_capacity(master.base_nodes.len());
        for base in &master.base_nodes {
            let mut node = base.clone();
            for var in &matching {
                if let Some(patch) = var.node_patches.get(&node.id) {
                    patch.apply_to(&mut node);
                }
            }
            if let Some(ov) = inst.overrides.get(&node.id) {
                ov.apply_to(&mut node);
            }
            node.bounds = Rect2D::new(
                inst.position.x + node.bounds.x * sx,
                inst.position.y + node.bounds.y * sy,
                node.bounds.width * sx.abs(),
                node.bounds.height * sy.abs(),
            );
            nodes.push(node);
        }

        Some(ResolvedInstance {
            instance_id: inst.id.clone(),
            master_id: master.id.clone(),
            master_revision: master.revision,
            matched_variants: matching.len(),
            nodes,
        })
    }

    /// Propagate all current master & variant definitions to every registered instance in O(M + I).
    pub fn sync_all_instances(&self) -> Vec<ResolvedInstance> {
        self.instances.keys().filter_map(|id| self.resolve_instance(id)).collect()
    }
}
