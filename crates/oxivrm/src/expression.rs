//! Facial expressions: morph targets, material colors and texture offsets.

use std::{
    collections::{BTreeMap, HashMap},
    sync::Arc,
};

use glam::Vec2;

use crate::{
    face::{Blinking, Mouth},
    material::{MToon, Material},
    motion::{approach, per_second},
};

macro_rules! presets {
    ($($preset:ident $name:literal,)*) => {
        /// The expressions VRM defines by name.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        #[allow(missing_docs)]
        pub enum Preset { $($preset,)* }

        impl Preset {
            /// Every preset.
            pub const ALL: &'static [Preset] = &[$(Preset::$preset,)*];

            /// The VRM 1.0 name, such as `happy`.
            pub fn name(self) -> &'static str {
                match self { $(Preset::$preset => $name,)* }
            }

            /// Looks a preset up by its VRM 1.0 name.
            pub fn from_name(name: &str) -> Option<Preset> {
                match name { $($name => Some(Preset::$preset),)* _ => None }
            }
        }
    };
}

presets! {
    Happy "happy", Angry "angry", Sad "sad", Relaxed "relaxed", Surprised "surprised",
    Aa "aa", Ih "ih", Ou "ou", Ee "ee", Oh "oh",
    Blink "blink", BlinkLeft "blinkLeft", BlinkRight "blinkRight",
    LookUp "lookUp", LookDown "lookDown", LookLeft "lookLeft", LookRight "lookRight",
    Neutral "neutral",
}

impl AsRef<str> for Preset {
    fn as_ref(&self) -> &str {
        self.name()
    }
}

/// What an expression does to lip sync, blinking or gaze while it is active.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Override {
    /// Leaves them alone.
    #[default]
    None,
    /// Switches them off.
    Block,
    /// Fades them out as the expression fades in.
    Blend,
    /// Like `Blend`, but takes away only this part, from 0 to 1. With 0.3, a
    /// blink under the full expression still closes the eyes by 70%.
    ///
    /// Files cannot say this, so set it yourself:
    ///
    /// ```no_run
    /// use oxivrm::{Override, Preset};
    ///
    /// # let mut avatar = oxivrm::Vrm::from_slice(&[]).unwrap();
    /// if let Some(angry) = avatar.expressions.get_mut(Preset::Angry) {
    ///     angry.override_blink = Override::Partly(0.3);
    /// }
    /// ```
    Partly(f32),
}

/// Expressions that others can override as a group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    /// Lip sync.
    Mouth,
    /// Blinking.
    Blink,
    /// Gaze.
    LookAt,
}

impl Group {
    fn of(preset: Option<Preset>) -> Option<Self> {
        use Preset::*;
        match preset? {
            Aa | Ih | Ou | Ee | Oh => Some(Self::Mouth),
            Blink | BlinkLeft | BlinkRight => Some(Self::Blink),
            LookUp | LookDown | LookLeft | LookRight => Some(Self::LookAt),
            _ => None,
        }
    }
}

/// A morph target of the avatar, from [`Expressions::morphs`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(missing_docs)]
pub struct Morph {
    /// Has the mesh.
    pub node: usize,
    pub index: usize,
    /// Nearly every file has these. Parts of a face can use the same name.
    pub name: Option<String>,
}

/// Every morph target. Copies of an avatar share it.
#[derive(Debug, Default)]
struct Morphs {
    list: Vec<Morph>,
    by_name: HashMap<String, Vec<usize>>,
}

/// Moves one morph target.
#[derive(Debug, Clone, Copy, PartialEq)]
#[allow(missing_docs)]
pub struct MorphBind {
    pub node: usize,
    pub index: usize,
    pub weight: f32,
}

/// A material color that expressions can change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(missing_docs)]
pub enum ColorKind {
    Color,
    Emission,
    Shade,
    Matcap,
    Rim,
    Outline,
}

/// Changes one color of a material. The target is linear RGBA.
#[derive(Debug, Clone, Copy, PartialEq)]
#[allow(missing_docs)]
pub struct ColorBind {
    pub material: usize,
    pub kind: ColorKind,
    pub target: [f32; 4],
}

/// Moves the textures of a material.
#[derive(Debug, Clone, Copy, PartialEq)]
#[allow(missing_docs)]
pub struct TextureBind {
    pub material: usize,
    pub offset: Vec2,
    pub scale: Vec2,
}

/// One expression. Give your own to [`Expressions::add`].
#[derive(Debug, Clone, Default)]
#[allow(missing_docs)]
pub struct Expression {
    /// The preset name, or the artist's own name.
    pub name: String,
    pub preset: Option<Preset>,
    /// Either fully on or fully off, switching at a weight of 0.5.
    pub is_binary: bool,
    /// The group this belongs to. Set it to let a custom mouth shape, for
    /// example, be overridden like the preset ones.
    pub group: Option<Group>,
    pub override_mouth: Override,
    pub override_blink: Override,
    pub override_look_at: Override,
    pub morphs: Vec<MorphBind>,
    pub colors: Vec<ColorBind>,
    pub textures: Vec<TextureBind>,
}

impl Expression {
    pub(crate) fn new(name: impl Into<String>, preset: Option<Preset>) -> Self {
        Self { name: name.into(), preset, group: Group::of(preset), ..Self::default() }
    }
}

/// Material values after expressions are applied.
#[derive(Debug, Clone, Copy, PartialEq)]
#[allow(missing_docs)]
pub struct MaterialState {
    /// Base color, linear RGBA.
    pub color: [f32; 4],
    pub emission: [f32; 3],
    pub shade: [f32; 3],
    pub matcap: [f32; 3],
    pub rim: [f32; 3],
    pub outline: [f32; 3],
    uv_weight: f32,
    uv_offset: Vec2,
    uv_scale: Vec2,
}

impl MaterialState {
    fn new(material: &Material) -> Self {
        let default = MToon::default();
        let mtoon = material.mtoon.as_ref().unwrap_or(&default);
        Self {
            color: material.color,
            emission: material.emission,
            shade: mtoon.shade_color,
            matcap: mtoon.matcap_color,
            rim: mtoon.rim_color,
            outline: mtoon.outline_color,
            uv_weight: 0.0,
            uv_offset: Vec2::ZERO,
            uv_scale: Vec2::ZERO,
        }
    }

    /// Offset and scale to use for a texture of this material, given the
    /// texture's own. Applies to every texture except the matcap.
    pub fn uv_transform(&self, offset: Vec2, scale: Vec2) -> (Vec2, Vec2) {
        let base = 1.0 - self.uv_weight;
        (offset * base + self.uv_offset, scale * base + self.uv_scale)
    }

    fn add(&mut self, base: &Self, bind: &ColorBind, weight: f32) {
        let (value, base): (&mut [f32], &[f32]) = match bind.kind {
            ColorKind::Color => (&mut self.color, &base.color),
            ColorKind::Emission => (&mut self.emission, &base.emission),
            ColorKind::Shade => (&mut self.shade, &base.shade),
            ColorKind::Matcap => (&mut self.matcap, &base.matcap),
            ColorKind::Rim => (&mut self.rim, &base.rim),
            ColorKind::Outline => (&mut self.outline, &base.outline),
        };
        for ((value, base), target) in value.iter_mut().zip(base).zip(bind.target) {
            *value += (target - base) * weight;
        }
    }
}

/// A weight that the app sets, and how firmly it holds it.
#[derive(Debug, Clone, Copy, Default)]
struct Held {
    weight: f32,
    goal: f32,
    /// Change per second.
    rate: f32,
    /// 1 replaces what animations say, 0 leaves it to them.
    hold: f32,
    /// Change of `hold` per second, once released.
    releasing: f32,
}

/// The avatar's expressions, their weights and their combined result.
///
/// Several things can move the same expression. For each one:
///
/// 1. animations go first,
/// 2. a weight you [`set`](Self::set) replaces theirs until you
///    [`release`](Self::release) it,
/// 3. [`mouth`](Self::mouth) replaces the mouth shapes while the avatar speaks,
///    the gaze replaces the look expressions, and [`blinking`](Self::blinking)
///    closes the eyes further but never opens them,
/// 4. expressions limit each other the way the avatar's artist chose,
/// 5. last, a morph that you [`set_morph`](Self::set_morph) yourself replaces
///    what expressions make of it.
#[derive(Debug, Clone, Default)]
pub struct Expressions {
    /// Lip sync.
    pub mouth: Mouth,
    /// Blinks by itself if set. Off by default.
    pub blinking: Option<Blinking>,
    list: Vec<Expression>,
    held: Vec<Held>,
    animated: Vec<f32>,
    /// Weights for looking up, down, left and right.
    look: Option<[f32; 4]>,
    /// All of the above combined.
    weights: Vec<f32>,
    by_name: HashMap<String, usize>,
    known: Arc<Morphs>,
    /// Weights that the app sets, by node and index.
    direct: BTreeMap<(usize, usize), f32>,
    base_morphs: Vec<Vec<f32>>,
    morphs: Vec<Vec<f32>>,
    materials: Vec<MaterialState>,
    /// Kept between frames so that updating does not allocate.
    shown: Vec<f32>,
}

impl Expressions {
    /// `morphs` holds each node's default morph weights, and `known` every morph.
    pub(crate) fn new(
        list: Vec<Expression>,
        mut morphs: Vec<Vec<f32>>,
        known: Vec<Morph>,
        materials: &[Material],
    ) -> Self {
        for bind in list.iter().flat_map(|e| &e.morphs) {
            // VRM starts from zero for every morph that an expression controls.
            morphs[bind.node][bind.index] = 0.0;
        }
        let mut by_name = HashMap::new();
        for (i, expression) in list.iter().enumerate() {
            by_name.entry(expression.name.clone()).or_insert(i);
        }
        let mut names: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, morph) in known.iter().enumerate() {
            if let Some(name) = &morph.name {
                names.entry(name.clone()).or_default().push(i);
            }
        }
        Self {
            mouth: Mouth::default(),
            blinking: None,
            held: vec![Held::default(); list.len()],
            animated: vec![0.0; list.len()],
            look: None,
            weights: vec![0.0; list.len()],
            list,
            by_name,
            known: Arc::new(Morphs { list: known, by_name: names }),
            direct: BTreeMap::new(),
            base_morphs: morphs.clone(),
            morphs,
            materials: materials.iter().map(MaterialState::new).collect(),
            shown: Vec::new(),
        }
    }

    /// The avatar's expressions. Many avatars lack some presets.
    pub fn list(&self) -> &[Expression] {
        &self.list
    }

    /// An expression by name or [`Preset`], to change its settings.
    pub fn get_mut(&mut self, name: impl AsRef<str>) -> Option<&mut Expression> {
        let index = *self.by_name.get(name.as_ref())?;
        self.list.get_mut(index)
    }

    /// Adds an expression, or replaces the one with the same name, which keeps its
    /// weight. Animations and everything here can move it from then on.
    ///
    /// Call it `blink`, for example, to let an avatar blink whose artist forgot
    /// about it: the names of a [`Preset`] also set `preset` and `group`, unless
    /// they are set already.
    ///
    /// ```no_run
    /// use oxivrm::{Expression, MorphBind};
    ///
    /// # let mut avatar = oxivrm::Vrm::from_slice(&[]).unwrap();
    /// let faces = &mut avatar.expressions;
    /// let shapes = faces.morphs().iter().filter(|m| m.name.as_deref() == Some("cheekPuff"));
    /// let morphs = shapes.map(|m| MorphBind { node: m.node, index: m.index, weight: 1.0 }).collect();
    /// faces.add(Expression { name: "pout".into(), morphs, ..Expression::default() });
    /// faces.fade("pout", 1.0, 0.2);
    /// ```
    pub fn add(&mut self, mut expression: Expression) {
        expression.preset = expression.preset.or_else(|| Preset::from_name(&expression.name));
        expression.group = expression.group.or_else(|| Group::of(expression.preset));
        // The order stays, because animations count on it while they play.
        if let Some(i) = self.index(&expression.name) {
            self.list[i] = expression;
            return;
        }
        self.by_name.insert(expression.name.clone(), self.list.len());
        self.list.push(expression);
        self.held.push(Held::default());
        self.animated.push(0.0);
        self.weights.push(0.0);
    }

    /// Every morph target of the avatar, also those that no expression moves.
    pub fn morphs(&self) -> &[Morph] {
        &self.known.list
    }

    /// Moves every morph target with this name, such as for face tracking, and
    /// holds it there whatever expressions do. `None` hands it back to them.
    /// Shows after the next [`crate::Vrm::update`]. Returns whether there is one.
    ///
    /// A weight of 1 is the shape as it was made. Others work too, even below 0.
    pub fn set_morph(&mut self, name: &str, weight: impl Into<Option<f32>>) -> bool {
        let known = self.known.clone();
        let Some(found) = known.by_name.get(name) else { return false };
        let weight = weight.into();
        found.iter().map(|i| &known.list[*i]).for_each(|m| _ = self.set_morph_at(m.node, m.index, weight));
        true
    }

    /// Like [`set_morph`](Self::set_morph), for a single one from [`morphs`](Self::morphs).
    pub fn set_morph_at(&mut self, node: usize, index: usize, weight: impl Into<Option<f32>>) -> bool {
        if index >= self.morph_weights(node).len() {
            return false;
        }
        match weight.into() {
            Some(weight) => self.direct.insert((node, index), if weight.is_finite() { weight } else { 0.0 }),
            None => self.direct.remove(&(node, index)),
        };
        true
    }

    pub(crate) fn index(&self, name: &str) -> Option<usize> {
        self.by_name.get(name).copied()
    }

    /// Sets the weight of an expression, from 0 to 1, and holds it there, also
    /// at 0, whatever animations do. Takes a name or a [`Preset`], and returns
    /// whether the avatar has that expression.
    pub fn set(&mut self, name: impl AsRef<str>, weight: f32) -> bool {
        self.fade(name, weight, 0.0)
    }

    /// Like [`set`](Self::set), but gets there evenly over `seconds`.
    pub fn fade(&mut self, name: impl AsRef<str>, weight: f32, seconds: f32) -> bool {
        let Some(i) = self.index(name.as_ref()) else { return false };
        let goal = if weight.is_nan() { 0.0 } else { weight.clamp(0.0, 1.0) };
        let now = self.chosen(i);
        let held = &mut self.held[i];
        *held = Held {
            weight: now,
            goal,
            rate: if seconds > 0.0 { (goal - now).abs() / seconds } else { f32::INFINITY },
            hold: 1.0,
            releasing: 0.0,
        };
        if seconds <= 0.0 {
            held.weight = goal;
        }
        self.weights[i] = self.chosen(i);
        true
    }

    /// Hands an expression back to animations over `seconds`. If none moves it,
    /// it fades to 0.
    pub fn release(&mut self, name: impl AsRef<str>, seconds: f32) {
        if let Some(i) = self.index(name.as_ref()) {
            self.held[i].releasing = per_second(seconds);
        }
    }

    /// The weight before mouth, blinking and gaze.
    fn chosen(&self, i: usize) -> f32 {
        let held = self.held[i];
        self.animated[i] * (1.0 - held.hold) + held.weight * held.hold
    }

    /// Takes the weights that animations give, in the order of the list.
    pub(crate) fn animate(&mut self, weights: impl Iterator<Item = f32>) {
        for (to, weight) in self.animated.iter_mut().zip(weights) {
            *to = weight.clamp(0.0, 1.0);
        }
    }

    /// Weights for looking up, down, left and right, or `None` to let go.
    pub(crate) fn look(&mut self, weights: Option<[f32; 4]>) {
        self.look = weights;
    }

    /// The weight that everything together gives, before expressions limit each
    /// other. Changes in [`crate::Vrm::update`].
    pub fn weight(&self, name: impl AsRef<str>) -> Option<f32> {
        self.index(name.as_ref()).map(|i| self.weights[i])
    }

    /// Releases every expression and every morph at once.
    pub fn reset(&mut self) {
        self.direct.clear();
        self.held.fill(Held::default());
        for i in 0..self.weights.len() {
            self.weights[i] = self.chosen(i);
        }
    }

    fn combine(&mut self, dt: f32) {
        for held in &mut self.held {
            held.weight = approach(held.weight, held.goal, held.rate, dt);
            if held.releasing > 0.0 {
                held.hold = approach(held.hold, 0.0, held.releasing, dt);
            }
        }
        for i in 0..self.weights.len() {
            self.weights[i] = self.chosen(i);
        }
        self.mouth.update(dt);
        let speaking = self.mouth.presence();
        if speaking > 0.0 {
            use Preset::*;
            for (preset, shape) in [Aa, Ih, Ou, Ee, Oh].into_iter().zip(self.mouth.shape()) {
                if let Some(i) = self.index(preset.name()) {
                    self.weights[i] += (shape - self.weights[i]) * speaking;
                }
            }
        }
        if let Some(look) = self.look {
            use Preset::*;
            for (preset, weight) in [LookUp, LookDown, LookLeft, LookRight].into_iter().zip(look) {
                if let Some(i) = self.index(preset.name()) {
                    self.weights[i] = weight;
                }
            }
        }
        if let Some(blinking) = &mut self.blinking {
            let closed = blinking.update(dt);
            // Some avatars can only close each eye on its own.
            let both: &[Preset] = match self.by_name.contains_key(Preset::Blink.name()) {
                true => &[Preset::Blink],
                false => &[Preset::BlinkLeft, Preset::BlinkRight],
            };
            for i in both.iter().filter_map(|preset| self.by_name.get(preset.name())) {
                self.weights[*i] = self.weights[*i].max(closed);
            }
        }
    }

    /// The weights that are shown: binary expressions snapped, overrides applied.
    /// In the order of [`Expressions::list`].
    pub fn effective_weights(&self) -> Vec<f32> {
        let mut weights = Vec::with_capacity(self.list.len());
        self.show(&mut weights);
        weights
    }

    fn show(&self, out: &mut Vec<f32>) {
        let snapped = |i: usize| match self.list[i].is_binary {
            true => f32::from(self.weights[i] > 0.5),
            false => self.weights[i],
        };
        let remaining = |group: Group| {
            let suppressed = self.list.iter().enumerate().filter(|(_, e)| e.group != Some(group));
            let suppressed = suppressed.map(|(i, e)| {
                let mode = match group {
                    Group::Mouth => e.override_mouth,
                    Group::Blink => e.override_blink,
                    Group::LookAt => e.override_look_at,
                };
                match mode {
                    Override::None => 0.0,
                    Override::Block => f32::from(snapped(i) > 0.0),
                    Override::Blend => snapped(i),
                    Override::Partly(part) => snapped(i) * part.clamp(0.0, 1.0),
                }
            });
            (1.0 - suppressed.sum::<f32>()).max(0.0)
        };
        let (mouth, blink, look_at) =
            (remaining(Group::Mouth), remaining(Group::Blink), remaining(Group::LookAt));
        let shown = self.list.iter().enumerate().map(|(i, e)| {
            let factor = match e.group {
                Some(Group::Mouth) => mouth,
                Some(Group::Blink) => blink,
                Some(Group::LookAt) => look_at,
                None => 1.0,
            };
            match e.is_binary && factor < 1.0 {
                true => 0.0,
                false => snapped(i) * factor,
            }
        });
        out.clear();
        out.extend(shown);
    }

    /// `materials` are at rest, and the app may have changed them since the last frame.
    pub(crate) fn update(&mut self, dt: f32, materials: &[Material]) {
        self.combine(dt);
        let mut weights = std::mem::take(&mut self.shown);
        self.show(&mut weights);
        self.materials.clear();
        self.materials.extend(materials.iter().map(MaterialState::new));
        for (morphs, base) in self.morphs.iter_mut().zip(&self.base_morphs) {
            morphs.copy_from_slice(base);
        }
        for (expression, weight) in self.list.iter().zip(weights.iter().copied()).filter(|(_, w)| *w > 0.0) {
            for bind in &expression.morphs {
                let morph = self.morphs.get_mut(bind.node).and_then(|m| m.get_mut(bind.index));
                if let Some(morph) = morph {
                    *morph += bind.weight * weight;
                }
            }
            for bind in &expression.colors {
                if let Some(state) = self.materials.get_mut(bind.material) {
                    state.add(&MaterialState::new(&materials[bind.material]), bind, weight);
                }
            }
            for bind in &expression.textures {
                if let Some(state) = self.materials.get_mut(bind.material) {
                    state.uv_weight += weight;
                    state.uv_offset += bind.offset * weight;
                    state.uv_scale += bind.scale * weight;
                }
            }
        }
        for (&(node, index), weight) in &self.direct {
            self.morphs[node][index] = *weight;
        }
        self.shown = weights;
    }

    /// Morph target weights for the mesh at `node`. Empty if it has none.
    pub fn morph_weights(&self, node: usize) -> &[f32] {
        self.morphs.get(node).map_or(&[], Vec::as_slice)
    }

    /// Current material values, in the order of [`crate::Vrm::materials`]. They
    /// start from the colors there in every [`crate::Vrm::update`].
    pub fn materials(&self) -> &[MaterialState] {
        &self.materials
    }
}
