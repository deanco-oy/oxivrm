//! Node constraints (`VRMC_node_constraint`): helper bones that follow others.

use glam::{Quat, Vec3};

use crate::node::{Nodes, dependency_order};

/// What a constraint does.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ConstraintKind {
    /// Copies the source's rotation around one local axis.
    Roll(Vec3),
    /// Points a local axis at the source.
    Aim(Vec3),
    /// Copies the source's rotation.
    Rotation,
}

/// Makes one node follow another.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Constraint {
    /// The node that is moved.
    pub node: usize,
    /// The node it follows.
    pub source: usize,
    /// What it does.
    pub kind: ConstraintKind,
    /// Strength, from 0 to 1.
    pub weight: f32,
    rest: Quat,
    source_rest: Quat,
}

impl Constraint {
    pub(crate) fn new(nodes: &Nodes, node: usize, source: usize, kind: ConstraintKind, weight: f32) -> Self {
        let (rest, source_rest) = (nodes[node].rotation, nodes[source].rotation);
        Self { node, source, kind, weight: weight.clamp(0.0, 1.0), rest, source_rest }
    }

    fn rotation(&self, nodes: &Nodes) -> Quat {
        let rest = self.rest;
        let source = nodes[self.source].rotation;
        let target = match self.kind {
            ConstraintKind::Rotation => rest * self.source_rest.inverse() * source,
            ConstraintKind::Roll(axis) => {
                let delta = rest.inverse() * source * self.source_rest.inverse() * rest;
                rest * Quat::from_rotation_arc(axis, (delta * axis).normalize()).inverse() * delta
            }
            ConstraintKind::Aim(axis) => {
                let parent = nodes.parent_world(self.node).1;
                let from = (parent * rest * axis).normalize();
                let to = nodes.position(self.source) - nodes.position(self.node);
                match to.try_normalize() {
                    Some(to) => parent.inverse() * Quat::from_rotation_arc(from, to) * parent * rest,
                    None => rest,
                }
            }
        };
        rest.slerp(target.normalize(), self.weight).normalize()
    }
}

/// All constraints of the avatar.
#[derive(Debug, Clone, Default)]
pub struct Constraints {
    list: Vec<Constraint>,
    order: Vec<usize>,
    by_node: Vec<Option<usize>>,
    /// Whether some constraints depend on each other in a loop.
    pub(crate) looped: bool,
}

impl Constraints {
    pub(crate) fn new(nodes: &Nodes, list: Vec<Constraint>) -> Self {
        let mut by_node = vec![None; nodes.len()];
        for (i, constraint) in list.iter().enumerate() {
            by_node[constraint.node] = Some(i);
        }
        let mut constraints = Self { list, order: Vec::new(), by_node, looped: false };
        let (order, looped) = dependency_order(nodes.len(), |node, deps| {
            deps.extend(nodes[node].parent());
            deps.extend(constraints.waits_for(node, |_| false));
        });
        (constraints.order, constraints.looped) = (order, looped);
        constraints
    }

    /// The constraints.
    pub fn list(&self) -> &[Constraint] {
        &self.list
    }

    /// The constraints, to change their kind or weight.
    pub fn list_mut(&mut self) -> impl Iterator<Item = (&mut ConstraintKind, &mut f32)> {
        self.list.iter_mut().map(|c| (&mut c.kind, &mut c.weight))
    }

    /// The constraint on a node.
    pub(crate) fn on(&self, node: usize) -> Option<&Constraint> {
        self.by_node.get(node).copied().flatten().map(|i| &self.list[i])
    }

    /// The node that must be up to date before the constraint on `node`. Roll
    /// and rotation read only the source's local rotation, so they wait for it
    /// only if something `moves` it.
    pub(crate) fn waits_for(&self, node: usize, moves: impl Fn(usize) -> bool) -> Option<usize> {
        let constraint = self.on(node)?;
        let source = constraint.source;
        let local = !matches!(constraint.kind, ConstraintKind::Aim(_));
        (!local || self.on(source).is_some() || moves(source)).then_some(source)
    }

    /// Applies the constraint on a node whose world transform is current.
    pub(crate) fn apply(&self, node: usize, nodes: &mut Nodes) {
        if let Some(constraint) = self.on(node) {
            nodes[node].rotation = constraint.rotation(nodes);
            nodes.update_one(node);
        }
    }

    /// Brings all world transforms up to date, applying constraints on the way.
    pub(crate) fn update(&self, nodes: &mut Nodes) {
        for &node in &self.order {
            nodes.update_one(node);
            self.apply(node, nodes);
        }
    }
}
