//! Turns Bevy's lights into light for avatars.

use std::f32::consts::PI;

use bevy::{
    camera::visibility::InheritedVisibility,
    color::{Color, ColorToComponents},
    ecs::prelude::*,
    light::{AmbientLight, DirectionalLight, GlobalAmbientLight, PointLight, SpotLight},
    math::Vec3,
    render::Extract,
    transform::components::GlobalTransform,
};
use oxivrm_wgpu::{Light, Lighting, RimLight};

use crate::{AvatarLook, LightSource, vec3};

/// A light of the world. Colors are linear, and not yet scaled by the exposure of a camera.
#[derive(Clone, Copy)]
enum Lamp {
    Directional {
        entity: Entity,
        /// Toward the light.
        direction: Vec3,
        color: Vec3,
    },
    Local {
        position: Vec3,
        color: Vec3,
        range: f32,
        /// Of a spot light.
        cone: Option<Cone>,
    },
}

/// Where a spot light points, and where it starts to fade and ends, in radians.
#[derive(Clone, Copy)]
struct Cone {
    direction: Vec3,
    inner: f32,
    outer: f32,
}

impl Cone {
    /// How much of the light at most reaches a body, whose middle is this way from the lamp.
    fn share(&self, way: Vec3) -> f32 {
        // About 1 m from the middle to the hands and feet.
        let size = (1.0 / way.length().max(1.0)).asin();
        let angle = (way.angle_between(self.direction) - size).max(0.0);
        let (inner, outer) = (self.inner.cos(), self.outer.cos());
        ((angle.cos() - outer) / (inner - outer).max(1e-4)).clamp(0.0, 1.0).powi(2)
    }
}

/// All lights in this frame.
#[derive(Resource, Default)]
pub(crate) struct Lamps {
    list: Vec<Lamp>,
    ambient: Vec3,
}

fn linear(color: Color) -> Vec3 {
    color.to_linear().to_vec3()
}

type Shown<'a, L> = (&'a L, &'a GlobalTransform, &'a InheritedVisibility);

pub(crate) fn extract(
    mut lamps: ResMut<Lamps>,
    suns: Extract<Query<(Entity, Shown<DirectionalLight>)>>,
    points: Extract<Query<Shown<PointLight>>>,
    spots: Extract<Query<Shown<SpotLight>>>,
    ambient: Extract<Option<Res<GlobalAmbientLight>>>,
) {
    lamps.list.clear();
    // Bevy's materials reflect a part of 1 / π of this light, and toon colors all of it.
    let suns = suns.iter().filter(|(_, (_, _, shown))| shown.get());
    lamps.list.extend(suns.map(|(entity, (light, place, _))| Lamp::Directional {
        entity,
        direction: place.back().into(),
        color: linear(light.color) * light.illuminance / PI,
    }));
    let points = points.iter().filter(|(.., shown)| shown.get());
    lamps.list.extend(points.map(|(light, place, _)| Lamp::Local {
        position: place.translation(),
        color: linear(light.color) * light.intensity / (4.0 * PI * PI),
        range: light.range,
        cone: None,
    }));
    let spots = spots.iter().filter(|(.., shown)| shown.get());
    lamps.list.extend(spots.map(|(light, place, _)| Lamp::Local {
        position: place.translation(),
        color: linear(light.color) * light.intensity / (4.0 * PI * PI),
        range: light.range,
        cone: Some(Cone {
            direction: place.forward().into(),
            inner: light.inner_angle,
            outer: light.outer_angle,
        }),
    }));
    lamps.ambient = ambient.as_ref().map_or(Vec3::ZERO, |a| linear(a.color) * a.brightness);
}

/// The light on avatars that stand at these places, the light that casts the main shadows, and how
/// bright the world is, up to 1.
pub(crate) fn on_avatars(
    lamps: &Lamps,
    look: &AvatarLook,
    exposure: f32,
    ambient: Option<&AmbientLight>,
    places: &[Vec3],
) -> (Lighting, Option<Entity>, f32) {
    // The one that casts shadows, if the app chooses the light but the world has a sun.
    let strength = |color: Vec3| color.max_element();
    let suns = lamps.list.iter().filter_map(|lamp| match *lamp {
        Lamp::Directional { entity, direction, color } => Some((entity, direction, color)),
        Lamp::Local { .. } => None,
    });
    let sun = suns.max_by(|a, b| strength(a.2).total_cmp(&strength(b.2)));
    if let LightSource::Fixed(lighting) = &look.light {
        return (lighting.clone(), sun.map(|s| s.0), 1.0);
    }
    let scale = exposure * look.brightness;
    let mut others: Vec<(f32, Light)> = lamps
        .list
        .iter()
        .filter_map(|lamp| match *lamp {
            Lamp::Directional { entity, direction, color } => (Some(entity) != sun.map(|s| s.0)).then(|| {
                let color = color * scale;
                (strength(color), Light::Directional { direction: vec3(direction), color: color.to_array() })
            }),
            Lamp::Local { position, color, range, cone } => {
                let nearest = places
                    .iter()
                    .min_by(|a, b| a.distance_squared(position).total_cmp(&b.distance_squared(position)))?;
                let way = *nearest - position;
                let far = way.length_squared().max(0.01);
                // As in Bevy, the light fades out toward its range.
                let in_range = (1.0 - (far / (range * range)).powi(2)).max(0.0).powi(2);
                let share = cone.map_or(1.0, |cone| cone.share(way));
                let color = color * (scale * in_range);
                let (position, shown) = (vec3(position), color.to_array());
                let light = match cone {
                    None => Light::Point { position, color: shown },
                    Some(Cone { direction, inner, outer }) => {
                        Light::Spot { position, direction: vec3(direction), color: shown, inner, outer }
                    }
                };
                Some((strength(color) * share / far, light))
            }
        })
        .filter(|(strength, _)| *strength > 1e-4)
        .collect();
    others.sort_by(|a, b| b.0.total_cmp(&a.0));
    others.truncate(Lighting::MAX_LIGHTS);

    let ambient = ambient.map_or(lamps.ambient, |a| linear(a.color) * a.brightness) * scale;
    let (direction, color) = sun.map_or((Vec3::Y, Vec3::ZERO), |(_, direction, color)| (direction, color));
    let color = color * scale;
    // Toon shading clips where light adds up to more than white, so turn everything down together.
    let all = strength(color + ambient);
    let down = if all > look.brightest { look.brightest / all } else { 1.0 };
    let level = (all + others.iter().map(|(strength, _)| strength).sum::<f32>()).min(1.0);
    let rim = look.rim.color.map(|c| c * level);
    let lighting = Lighting {
        direction: vec3(direction),
        color: (color * down).to_array(),
        sky: (ambient * down).to_array(),
        ground: (ambient * down).to_array(),
        rim: RimLight { color: rim, ..look.rim },
        lights: others.into_iter().map(|(_, light)| dimmed(light, down)).collect(),
    };
    (lighting, sun.map(|s| s.0), level)
}

fn dimmed(light: Light, by: f32) -> Light {
    match light {
        Light::Directional { direction, color } => {
            Light::Directional { direction, color: color.map(|c| c * by) }
        }
        Light::Point { position, color } => Light::Point { position, color: color.map(|c| c * by) },
        Light::Spot { position, direction, color, inner, outer } => {
            Light::Spot { position, direction, color: color.map(|c| c * by), inner, outer }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sun(color: Vec3) -> Lamp {
        Lamp::Directional { entity: Entity::PLACEHOLDER, direction: Vec3::Y, color }
    }

    fn lamp(x: f32, color: f32) -> Lamp {
        let position = Vec3::new(x, 0.0, 0.0);
        Lamp::Local { position, color: Vec3::splat(color), range: 20.0, cone: None }
    }

    fn light(list: Vec<Lamp>, ambient: f32) -> Lighting {
        let lamps = Lamps { list, ambient: Vec3::splat(ambient) };
        on_avatars(&lamps, &AvatarLook::default(), 1.0, None, &[Vec3::ZERO]).0
    }

    #[test]
    fn bright_worlds_keep_their_balance_but_not_more_than_white() {
        let dim = light(vec![sun(Vec3::splat(0.4))], 0.1);
        assert_eq!((dim.color, dim.sky), ([0.4; 3], [0.1; 3]));
        let bright = light(vec![sun(Vec3::splat(8.0))], 2.0);
        assert!((bright.color[0] - 0.8).abs() < 1e-5 && (bright.sky[0] - 0.2).abs() < 1e-5);
    }

    #[test]
    fn the_strongest_lamps_near_an_avatar_win() {
        let list = vec![lamp(10.0, 5.0), lamp(1.0, 0.5), lamp(2.0, 0.5), lamp(3.0, 0.5), lamp(4.0, 0.5)];
        let chosen = light(list, 0.0).lights;
        assert_eq!(chosen.len(), Lighting::MAX_LIGHTS);
        let at = |i: usize| match chosen[i] {
            Light::Point { position, .. } => position.x,
            _ => panic!(),
        };
        assert_eq!([at(0), at(1), at(2), at(3)], [1.0, 2.0, 3.0, 10.0]);
        assert!(light(vec![lamp(30.0, 5.0)], 0.0).lights.is_empty(), "out of range");
    }

    #[test]
    fn a_spot_light_that_points_away_does_nothing() {
        let spot = |direction| Lamp::Local {
            position: Vec3::X,
            color: Vec3::ONE,
            range: 20.0,
            cone: Some(Cone { direction, inner: 0.4, outer: 0.6 }),
        };
        assert_eq!(light(vec![spot(Vec3::NEG_X)], 0.0).lights.len(), 1);
        assert_eq!(light(vec![spot(Vec3::X)], 0.0).lights.len(), 0);
        let far = |angle: f32| Lamp::Local {
            position: Vec3::X * 5.0,
            color: Vec3::ONE,
            range: 20.0,
            cone: Some(Cone { direction: Vec3::new(-angle.cos(), angle.sin(), 0.0), inner: 0.1, outer: 0.2 }),
        };
        assert_eq!(light(vec![far(0.3)], 0.0).lights.len(), 1, "it may still reach the head");
        assert_eq!(light(vec![far(0.6)], 0.0).lights.len(), 0);
    }

    #[test]
    fn a_dark_world_has_no_edges_of_light() {
        assert_eq!(light(Vec::new(), 0.0).rim.color, [0.0; 3]);
    }
}
