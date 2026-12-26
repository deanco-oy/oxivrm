//! Avatars in the main world: loading, placing and moving them.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError},
};

use bevy::{
    app::{App, PostUpdate},
    asset::{AssetEvent, AssetId, Assets, Handle},
    camera::visibility::{InheritedVisibility, Visibility, VisibilitySystems},
    ecs::prelude::*,
    log::{error, warn},
    math::{Quat, Vec3},
    prelude::{Deref, DerefMut},
    tasks::{AsyncComputeTaskPool, Task, block_on, poll_once},
    time::Time,
    transform::{
        TransformSystems,
        components::{GlobalTransform, Transform},
    },
};
use oxivrm::{Animation, Bone, Mount, Play};
use oxivrm_wgpu::Loader;

use crate::{AvatarFile, AvatarPlugin, MotionFile, vec3};

/// Shows an avatar. Once it is loaded, the entity gets a [`Vrm`] component.
///
/// The entity's `Transform` places it. The avatar faces +Z, so `Transform::looking_at` turns its
/// back to the target; to turn its face there, look at the opposite direction. Only uniform
/// scales work.
#[derive(Component, Debug, Clone, PartialEq, Eq)]
#[require(Transform, Visibility, Animator)]
pub struct Avatar(pub Handle<AvatarFile>);

/// The pose, expressions, gaze, hair and materials of an avatar. Appears once it is loaded.
///
/// Bevy's `Transform` sets its `nodes.placement`. Positions in it are in Bevy's world, but of the
/// types in [`oxivrm::glam`].
#[derive(Component, Deref, DerefMut)]
pub struct Vrm(pub oxivrm::Vrm);

/// Plays and mixes animations. Every avatar has one.
#[derive(Component, Deref, DerefMut, Default)]
pub struct Animator(pub oxivrm::Animator);

/// Repeats the first animation of a file on layer 0. Change it to move over to another one. For
/// everything else, use the [`Animator`].
#[derive(Component, Debug, Clone, PartialEq, Eq)]
pub struct Motion(pub Handle<MotionFile>);

/// The app advances this avatar itself, by calling `animator.update` and `vrm.update` in
/// [`PostUpdate`] in [`AvatarSystems::Drive`]. Use it for feet on uneven ground
/// (`vrm.update_on`), or to stop time for one avatar.
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct SelfDriven;

/// Keeps an entity in an avatar's hand, on its head or on any other bone, with its children.
/// `Mount::grip` fits the hand of every avatar.
#[derive(Component, Debug, Clone, PartialEq)]
#[require(Transform)]
pub struct Held {
    /// The avatar.
    pub by: Entity,
    /// Where on the avatar, and how the entity is turned. Replaces the entity's `Transform`.
    pub mount: Mount,
}

/// Goes on a camera that is at an avatar's eyes, and leaves the head of that avatar out of the
/// camera's picture. Its shadow and other cameras keep the head.
///
/// To let the camera move with the head, also give it a [`Held`]:
///
/// ```no_run
/// # use bevy::prelude::*;
/// # use oxivrm_bevy::{FirstPerson, Held, Vrm};
/// fn look_through_eyes(
///     avatar: Single<(Entity, &Vrm), Added<Vrm>>,
///     camera: Single<Entity, With<Camera3d>>,
///     mut commands: Commands,
/// ) {
///     let (avatar, vrm) = *avatar;
///     if let Some(mount) = FirstPerson::eyes(vrm) {
///         commands.entity(*camera).insert((FirstPerson(avatar), Held { by: avatar, mount }));
///     }
/// }
/// ```
///
/// The projection's `near` should be small, about 0.05.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct FirstPerson(pub Entity);

impl FirstPerson {
    /// Where the eyes are, for a camera that looks the way the head is turned. `None` if the avatar
    /// has no head.
    pub fn eyes(vrm: &oxivrm::Vrm) -> Option<Mount> {
        let (head, turned) = vrm.humanoid.world(&vrm.nodes, Bone::Head)?;
        let (_, rotation, eyes) =
            oxivrm_wgpu::Camera::from_eyes(vrm)?.view.inverse().to_scale_rotation_translation();
        let back = turned.inverse();
        let translation = back * (eyes - head) / vrm.nodes.placement.scale;
        Some(Mount { translation, rotation: back * rotation, ..Mount::new(Bone::Head) })
    }
}

/// What happens to avatars in [`PostUpdate`], in this order.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AvatarSystems {
    /// Files that have been loaded become avatars.
    Load,
    /// Avatars take their place from Bevy's transforms, which are ready by now.
    Place,
    /// Animations, expressions, hair and clothes move on.
    Drive,
    /// What avatars hold follows them.
    Follow,
}

/// The avatar on the GPU. Appears together with [`Vrm`].
#[derive(Component)]
pub struct Drawn {
    pub(crate) gpu: Arc<Mutex<oxivrm_wgpu::Avatar>>,
    /// Where it came from.
    file: AssetId<AvatarFile>,
    /// By how many seconds it has moved in this frame. `None` if it has not.
    pub(crate) moved: Option<f32>,
    /// By how many seconds to move it in the next frame, found out while drawing. `None` skips it.
    pub(crate) due: Arc<Mutex<Option<f32>>>,
    /// Whether it was hidden, so it may have been moved without its hair knowing.
    hidden: bool,
}

impl Drawn {
    /// Shows or hides the mesh at a node, for every camera.
    pub fn set_visible(&self, node: usize, visible: bool) {
        lock(&self.gpu).set_visible(node, visible);
    }

    /// Bytes of GPU memory that this avatar uses. Avatars from the same file share most of them.
    pub fn gpu_bytes(&self) -> u64 {
        lock(&self.gpu).gpu_bytes()
    }
}

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Comes from the render world as soon as it knows Bevy's picture.
#[derive(Resource, Clone, Default)]
pub(crate) struct SharedLoader(pub Arc<OnceLock<Loader>>);

#[derive(Resource, Clone, Copy)]
pub(crate) struct Pace {
    /// Whether distant avatars move less often.
    pub crowds: bool,
}

enum Upload {
    Working(Task<Result<oxivrm_wgpu::Avatar, oxivrm_wgpu::Error>>),
    /// The first avatar from the file. Others share its meshes and textures.
    Ready(Arc<Mutex<oxivrm_wgpu::Avatar>>),
    Failed,
}

#[derive(Resource, Default)]
struct Uploads(HashMap<AssetId<AvatarFile>, Upload>);

pub(crate) fn build(app: &mut App, plugin: AvatarPlugin) {
    #[cfg(feature = "crowds")]
    let crowds = plugin.crowds;
    #[cfg(not(feature = "crowds"))]
    let (crowds, _) = (false, plugin);
    app.insert_resource(Pace { crowds })
        .init_resource::<SharedLoader>()
        .init_resource::<Uploads>()
        .configure_sets(
            PostUpdate,
            (AvatarSystems::Load, AvatarSystems::Place, AvatarSystems::Drive, AvatarSystems::Follow)
                .chain()
                .after(TransformSystems::Propagate)
                .before(VisibilitySystems::UpdateFrusta)
                .before(VisibilitySystems::CheckVisibility),
        )
        .add_systems(PostUpdate, (forget, upload, appear).chain().in_set(AvatarSystems::Load))
        .add_systems(PostUpdate, place.in_set(AvatarSystems::Place))
        .add_systems(PostUpdate, (start_motions, drive).chain().in_set(AvatarSystems::Drive))
        .add_systems(PostUpdate, follow.in_set(AvatarSystems::Follow));
}

/// Frees files that nobody uses, and reads changed ones again.
fn forget(
    mut events: MessageReader<AssetEvent<AvatarFile>>,
    mut uploads: ResMut<Uploads>,
    avatars: Query<(Entity, &Avatar), With<Drawn>>,
    mut commands: Commands,
) {
    for event in events.read() {
        match event {
            AssetEvent::Modified { id } => {
                uploads.0.remove(id);
                for (entity, _) in avatars.iter().filter(|(_, a)| a.0.id() == *id) {
                    commands.entity(entity).remove::<(Vrm, Drawn)>();
                }
            }
            AssetEvent::Removed { id } => {
                uploads.0.remove(id);
            }
            _ => {}
        }
    }
}

/// Sends new files to the GPU, on other threads.
fn upload(files: Res<Assets<AvatarFile>>, shared: Res<SharedLoader>, mut uploads: ResMut<Uploads>) {
    let Some(loader) = shared.0.get() else { return };
    for (id, file) in files.iter() {
        if uploads.0.contains_key(&id) {
            continue;
        }
        let Some(gltf) = lock(&file.gltf).take() else { continue };
        let (loader, vrm) = (loader.clone(), file.vrm.clone());
        let task = AsyncComputeTaskPool::get().spawn(async move { loader.load(&gltf, &vrm) });
        uploads.0.insert(id, Upload::Working(task));
    }
    for upload in uploads.0.values_mut() {
        let Upload::Working(task) = upload else { continue };
        *upload = match block_on(poll_once(task)) {
            None => continue,
            Some(Ok(avatar)) => {
                avatar.warnings.iter().for_each(|w| warn!("avatar: {w}"));
                Upload::Ready(Arc::new(Mutex::new(avatar)))
            }
            Some(Err(e)) => {
                error!("an avatar cannot be drawn: {e}");
                Upload::Failed
            }
        };
    }
}

fn appear(
    files: Res<Assets<AvatarFile>>,
    shared: Res<SharedLoader>,
    uploads: Res<Uploads>,
    avatars: Query<(Entity, &Avatar, Option<&Drawn>)>,
    mut commands: Commands,
) {
    let Some(loader) = shared.0.get() else { return };
    let ready = |avatar: &Avatar| match uploads.0.get(&avatar.0.id()) {
        Some(Upload::Ready(first)) => Some((first, &files.get(&avatar.0)?.vrm)),
        _ => None,
    };
    let mut given: Vec<AssetId<AvatarFile>> = Vec::new();
    // An avatar that gets another file keeps the old one until the new one is there.
    for (entity, avatar, drawn) in &avatars {
        if drawn.is_some_and(|d| d.file == avatar.0.id()) {
            continue;
        }
        let Some((first, vrm)) = ready(avatar) else { continue };
        // The first one is free if only the list of uploads knows it.
        let gpu = if Arc::strong_count(first) == 1 && !given.contains(&avatar.0.id()) {
            given.push(avatar.0.id());
            first.clone()
        } else {
            Arc::new(Mutex::new(loader.copy(&lock(first), vrm)))
        };
        for node in (0..vrm.nodes.len()).filter(|&i| vrm.nodes[i].mesh.is_some()) {
            lock(&gpu).set_visible(node, true);
        }
        let due = Arc::new(Mutex::new(Some(0.0)));
        let drawn = Drawn { gpu, file: avatar.0.id(), moved: None, due, hidden: false };
        // Without removing the old ones, they would not count as added.
        commands.entity(entity).remove::<(Vrm, Drawn)>().insert((Vrm(vrm.clone()), drawn));
    }
}

fn place(mut avatars: Query<(&GlobalTransform, &mut Vrm)>) {
    for (transform, mut vrm) in &mut avatars {
        let new = vrm.is_added();
        let (scale, rotation, translation) = transform.to_scale_rotation_translation();
        let placement = &mut vrm.nodes.placement;
        placement.translation = vec3(translation);
        placement.rotation = oxivrm::glam::Quat::from_array(rotation.to_array());
        placement.scale = (scale.x + scale.y + scale.z) / 3.0;
        if new {
            // It appears with its hair hanging, not falling.
            vrm.settle_springs();
        }
    }
}

/// The animation that [`Motion`] has started.
#[derive(Component)]
struct Started(AssetId<MotionFile>);

fn start_motions(
    files: Res<Assets<MotionFile>>,
    mut avatars: Query<(Entity, &Motion, &mut Animator, Option<&Started>), With<Vrm>>,
    mut stopped: RemovedComponents<Motion>,
    mut playing: Query<&mut Animator, (With<Started>, Without<Motion>)>,
    mut commands: Commands,
) {
    for (entity, motion, mut animator, started) in &mut avatars {
        let id = motion.0.id();
        if started.is_some_and(|s| s.0 == id) {
            continue;
        }
        let first = files.get(id).and_then(|f| f.animations.first());
        let Some(animation): Option<&Arc<Animation>> = first else { continue };
        animator.play(0, animation.clone(), Play::default());
        commands.entity(entity).insert(Started(id));
    }
    for entity in stopped.read() {
        if let Ok(mut animator) = playing.get_mut(entity) {
            animator.stop(0, Play::default().fade);
            commands.entity(entity).remove::<Started>();
        }
    }
}

fn drive(
    time: Res<Time>,
    pace: Res<Pace>,
    mut avatars: Query<(&mut Vrm, &mut Animator, &mut Drawn, &InheritedVisibility, Has<SelfDriven>)>,
) {
    let step = time.delta_secs();
    avatars.par_iter_mut().for_each(|(mut vrm, mut animator, mut drawn, visible, self_driven)| {
        let new = vrm.is_added();
        drawn.moved = match () {
            _ if !visible.get() => None,
            _ if self_driven => Some(step),
            // Only the last frame knows how large it is in the picture.
            _ if pace.crowds && !new => lock(&drawn.due).take(),
            _ => Some(step),
        };
        let back = std::mem::replace(&mut drawn.hidden, !visible.get()) && visible.get();
        if let Some(step) = drawn.moved.filter(|_| !self_driven) {
            animator.update(step, &mut vrm);
            if back {
                vrm.reset_springs();
            }
            vrm.update(step);
        }
    });
}

fn follow(
    avatars: Query<&Vrm>,
    held: Query<(Entity, &Held)>,
    mut places: Query<&mut GlobalTransform>,
    transforms: Query<&Transform>,
    children: Query<&Children>,
) {
    for (entity, held) in &held {
        let Ok(vrm) = avatars.get(held.by) else { continue };
        let at = held.mount.placement(vrm);
        let place = GlobalTransform::from(Transform {
            translation: Vec3::from_array(at.translation.to_array()),
            rotation: Quat::from_array(at.rotation.to_array()),
            scale: Vec3::splat(at.scale),
        });
        let mut todo = vec![(entity, place)];
        while let Some((entity, place)) = todo.pop() {
            if let Ok(mut old) = places.get_mut(entity) {
                *old = place;
            }
            for child in children.get(entity).into_iter().flatten() {
                if let Ok(transform) = transforms.get(*child) {
                    todo.push((*child, place * *transform));
                }
            }
        }
    }
}
