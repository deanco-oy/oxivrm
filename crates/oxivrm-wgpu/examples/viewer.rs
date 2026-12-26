//! Shows avatars in a window: `viewer avatar.vrm [more.vrm ...] [animation.vrma]
//! [room.glb ...]`. Rooms and props can be .glb or .gltf files.
//!
//! Drag to look around, drag with the right button to move the view, and
//! scroll to zoom. Keys: 1 to 6 change the mood, E the expression, P switches
//! between plain MToon and the improved look, S shadows, B body shadows, G glow, T a
//! see-through window, W wind, L the springs and colliders as lines, and Q the
//! quality.

mod common;

use std::{
    error::Error,
    f32::consts::FRAC_PI_2,
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};

use oxivrm::{
    Animation, Animator, Blinking, Bone, Follow, Gltf, Line, PhysicsView, Play, Preset, Prop, Repeat, Vrm,
    glam::{EulerRot, Quat, Vec3},
};
use oxivrm_wgpu::{Avatar, Background, Camera, Glow, Lighting, Model, Quality, Renderer, Scene, Style, wgpu};
use winit::{
    application::ApplicationHandler,
    dpi::PhysicalPosition,
    event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    keyboard::Key,
    window::{Window, WindowId},
};

const MOODS: [&str; 6] = ["studio", "day", "sunset", "night", "candle", "neon"];
const FACES: [Option<Preset>; 6] = [
    None,
    Some(Preset::Happy),
    Some(Preset::Relaxed),
    Some(Preset::Surprised),
    Some(Preset::Sad),
    Some(Preset::Angry),
];

/// Each frame asks for the next one. If the system loses that request, or the window could not be
/// drawn to, this is how long it takes to ask again.
const ASK_AGAIN: Duration = Duration::from_millis(250);

struct Character {
    file: String,
    vrm: Vrm,
    animator: Animator,
}

struct Screen {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    can_see_through: bool,
    backend: wgpu::Backend,
    device: wgpu::Device,
    queue: wgpu::Queue,
    renderer: Renderer,
    avatars: Vec<Avatar>,
    props: Vec<(Prop, Model)>,
    loading: Option<mpsc::Receiver<Result<Vec<Avatar>, String>>>,
}

struct Viewer {
    characters: Vec<Character>,
    /// Files of rooms and props.
    props: Vec<String>,
    screen: Option<Screen>,
    scene: Scene,
    see_through: bool,
    show_physics: bool,
    lines: Vec<Line>,
    mood: usize,
    faded_from: (Lighting, Instant),
    face: usize,
    quality: Quality,
    yaw: f32,
    pitch: f32,
    distance: f32,
    target: Vec3,
    mouse: PhysicalPosition<f64>,
    dragging: Option<MouseButton>,
    last_frame: Instant,
    ask_again: Instant,
    covered: bool,
    counted: (u32, Instant),
}

impl Screen {
    fn new(
        events: &ActiveEventLoop,
        characters: &[Character],
        props: &[String],
        quality: Quality,
    ) -> Result<Self, Box<dyn Error>> {
        let attributes = Window::default_attributes().with_title("oxivrm").with_transparent(true);
        let window = Arc::new(events.create_window(attributes)?);
        // WGPU_BACKEND=vulkan or dx12 loads only that driver.
        let mut options = wgpu::InstanceDescriptor::new_without_display_handle_from_env();
        // The usual one cannot be see-through.
        options.backend_options.dx12.presentation_system =
            wgpu::Dx12SwapchainKind::from_env().unwrap_or(wgpu::Dx12SwapchainKind::DxgiFromVisual);
        let instance = wgpu::Instance::new(options);
        let surface = instance.create_surface(window.clone())?;
        let options =
            wgpu::RequestAdapterOptions { compatible_surface: Some(&surface), ..Default::default() };
        let adapter = pollster::block_on(instance.request_adapter(&options))?;
        let device = oxivrm_wgpu::device_descriptor(&adapter);
        let (device, queue) = pollster::block_on(adapter.request_device(&device))?;
        let size = window.inner_size();
        let mut config = surface
            .get_default_config(&adapter, size.width.max(1), size.height.max(1))
            .ok_or("the GPU cannot draw to this window")?;
        config.present_mode = wgpu::PresentMode::AutoVsync;
        let see_through = wgpu::CompositeAlphaMode::PreMultiplied;
        let can_see_through = surface.get_capabilities(&adapter).alpha_modes.contains(&see_through);
        if can_see_through {
            config.alpha_mode = see_through;
        }
        let backend = adapter.get_info().backend;
        surface.configure(&device, &config);
        let renderer = Renderer::new(&device, &queue, config.format, quality);
        let mut screen = Self {
            window,
            surface,
            config,
            can_see_through,
            backend,
            device,
            queue,
            renderer,
            avatars: Vec::new(),
            props: Vec::new(),
            loading: None,
        };
        screen.load(characters);
        screen.load_props(props)?;
        Ok(screen)
    }

    fn set_quality(
        &mut self,
        characters: &[Character],
        props: &[String],
        quality: Quality,
    ) -> Result<(), Box<dyn Error>> {
        self.renderer = Renderer::new(&self.device, &self.queue, self.config.format, quality);
        // Free the old ones first.
        self.avatars.clear();
        self.props.clear();
        self.load(characters);
        self.load_props(props)
    }

    fn load_props(&mut self, props: &[String]) -> Result<(), Box<dyn Error>> {
        for file in props {
            let gltf = Gltf::from_path(file)?;
            let mut prop = Prop::from_gltf(&gltf)?;
            prop.animations.iter_mut().for_each(|a| a.play(1.0, Repeat::Loop));
            let model = Model::new(&self.device, &self.queue, &self.renderer, &gltf, &prop)?;
            prop.warnings.iter().chain(&model.warnings).for_each(|w| eprintln!("warning: {w}"));
            self.props.push((prop, model));
        }
        Ok(())
    }

    /// Loads the avatars on another thread, so that the window keeps working.
    fn load(&mut self, characters: &[Character]) {
        let files: Vec<_> = characters.iter().map(|c| c.file.clone()).collect();
        let loader = self.renderer.loader(&self.device, &self.queue);
        let (send, receive) = mpsc::channel();
        self.loading = Some(receive);
        std::thread::spawn(move || {
            // Read again, because keeping the files would take more memory than all the rest.
            let load = |file: &String| -> Result<Avatar, Box<dyn Error>> {
                let gltf = Gltf::from_vec(std::fs::read(file)?)?;
                Ok(loader.load(&gltf, &Vrm::from_gltf(&gltf)?)?)
            };
            let avatars = files.iter().map(|file| load(file).map_err(|e| format!("{file}: {e}")));
            // Nobody listens any more if the quality changed again.
            let _ = send.send(avatars.collect());
        });
    }

    fn finish_loading(&mut self) {
        let Some(result) = self.loading.as_ref().and_then(|loading| loading.try_recv().ok()) else { return };
        self.loading = None;
        match result {
            Ok(avatars) => self.avatars = avatars,
            Err(error) => eprintln!("{error}"),
        }
        self.avatars.iter().flat_map(|a| &a.warnings).for_each(|w| eprintln!("warning: {w}"));
    }

    fn resize(&mut self) {
        let size = self.window.inner_size();
        // Minimized windows have no size on some systems.
        if size.width == 0 || size.height == 0 {
            return;
        }
        (self.config.width, self.config.height) = (size.width, size.height);
        self.surface.configure(&self.device, &self.config);
    }

    fn is_minimized(&self) -> bool {
        let size = self.window.inner_size();
        size.width == 0 || size.height == 0 || self.window.is_minimized() == Some(true)
    }

    /// Returns false if the window cannot be drawn to right now.
    fn draw(&mut self, scene: &Scene) -> bool {
        use wgpu::CurrentSurfaceTexture as Frame;
        let frame = match self.surface.get_current_texture() {
            Frame::Success(frame) | Frame::Suboptimal(frame) => frame,
            Frame::Outdated | Frame::Lost => {
                self.resize();
                return true;
            }
            Frame::Timeout | Frame::Occluded | Frame::Validation => return false,
        };
        let view = frame.texture.create_view(&Default::default());
        let size = (self.config.width, self.config.height);
        let avatars: Vec<&Avatar> = self.avatars.iter().collect();
        let props: Vec<_> = self.props.iter().map(|(_, model)| model).collect();
        self.renderer.render_with_props(&self.device, &self.queue, &view, size, scene, &avatars, &props);
        self.window.pre_present_notify();
        self.queue.present(frame);
        true
    }
}

impl Viewer {
    fn frame(&mut self) {
        let Some(screen) = &mut self.screen else { return };
        self.ask_again = Instant::now() + ASK_AGAIN;
        screen.finish_loading();
        if self.covered || screen.is_minimized() {
            return;
        }
        // Everything stands still while the window is hidden.
        let dt = self.last_frame.elapsed().as_secs_f32().min(1.0);
        self.last_frame = Instant::now();

        let turn = Quat::from_euler(EulerRot::YXZ, self.yaw, -self.pitch, 0.0);
        let eye = self.target + turn * Vec3::Z * self.distance;
        self.scene.camera = Camera::look_at(eye, self.target);
        let fade = (self.faded_from.1.elapsed().as_secs_f32() / 0.8).min(1.0);
        let (lighting, background) = common::mood(MOODS[self.mood]);
        self.scene.lighting = self.faded_from.0.blend(&lighting, fade * fade * (3.0 - 2.0 * fade));
        self.scene.background = if self.see_through { Background::Transparent } else { background };

        for (character, avatar) in self.characters.iter_mut().zip(&mut screen.avatars) {
            character.vrm.look_at_point(eye);
            character.animator.update(dt, &mut character.vrm);
            character.vrm.update(dt);
            avatar.update(&screen.queue, &character.vrm, dt);
        }
        self.lines.clear();
        if self.show_physics {
            for Character { vrm, .. } in &self.characters {
                PhysicsView::default().lines(&vrm.springs, &vrm.nodes, &mut self.lines);
            }
        }
        screen.renderer.set_lines(&screen.device, &screen.queue, &self.lines, 0.3);
        for (prop, model) in &mut screen.props {
            if prop.animate(dt) {
                model.update(&screen.queue, prop);
            }
        }
        let drawn = screen.draw(&self.scene);

        self.counted.0 += 1;
        let seconds = self.counted.1.elapsed().as_secs_f32();
        if seconds > 1.0 {
            let rate = self.counted.0 as f32 / seconds;
            screen.window.set_title(&format!("oxivrm, {}, {rate:.0} fps", MOODS[self.mood]));
            self.counted = (0, Instant::now());
        }
        if drawn {
            screen.window.request_redraw();
        }
    }

    fn key(&mut self, key: &str) {
        let style = &mut self.scene.style;
        match key {
            "p" => *style = if style.extras { Style::PLAIN } else { Style::default() },
            "s" => style.shadows = !style.shadows,
            "b" => {
                style.body_shadow = if style.body_shadow.is_some() { None } else { Some(Default::default()) };
            }
            "g" => {
                let strength = if self.scene.glow.strength > 0.0 { 0.0 } else { Glow::default().strength };
                self.scene.glow.strength = strength;
            }
            "t" => {
                self.see_through = !self.see_through;
                if let Some(Screen { can_see_through: false, backend, .. }) = self.screen
                    && self.see_through
                {
                    eprintln!("warning: the window stays opaque, because {backend} offers nothing else here");
                    if cfg!(windows) && backend != wgpu::Backend::Dx12 {
                        eprintln!("set the environment variable WGPU_BACKEND to dx12 and start again");
                    }
                }
            }
            "l" => self.show_physics = !self.show_physics,
            "w" => {
                for Character { vrm, .. } in &mut self.characters {
                    let calm = vrm.springs.wind == Vec3::ZERO;
                    vrm.springs.wind = if calm { Vec3::new(0.6, 0.0, 0.2) } else { Vec3::ZERO };
                    vrm.springs.gusts = 0.8;
                }
            }
            "e" => {
                let next = (self.face + 1) % FACES.len();
                for Character { vrm, .. } in &mut self.characters {
                    if let Some(old) = FACES[self.face] {
                        vrm.expressions.fade(old, 0.0, 0.25);
                    }
                    if let Some(new) = FACES[next] {
                        vrm.expressions.fade(new, 1.0, 0.25);
                    }
                }
                self.face = next;
            }
            "q" => {
                self.quality = match self.quality {
                    Quality::Low => Quality::Medium,
                    Quality::Medium => Quality::High,
                    Quality::High => Quality::Low,
                };
                println!("quality: {:?}", self.quality);
                if let Some(screen) = &mut self.screen
                    && let Err(error) = screen.set_quality(&self.characters, &self.props, self.quality)
                {
                    eprintln!("{error}");
                }
            }
            _ => {
                let number = key.parse::<usize>().unwrap_or(0);
                if (1..=MOODS.len()).contains(&number) {
                    self.faded_from = (self.scene.lighting.clone(), Instant::now());
                    self.mood = number - 1;
                }
            }
        }
    }

    fn drag(&mut self, to: PhysicalPosition<f64>) {
        let (x, y) = ((to.x - self.mouse.x) as f32, (to.y - self.mouse.y) as f32);
        self.mouse = to;
        match self.dragging {
            Some(MouseButton::Left) => {
                self.yaw -= x * 0.008;
                self.pitch = (self.pitch + y * 0.008).clamp(-FRAC_PI_2, FRAC_PI_2);
            }
            Some(_) => {
                let turn = Quat::from_euler(EulerRot::YXZ, self.yaw, -self.pitch, 0.0);
                self.target += turn * Vec3::new(-x, y, 0.0) * self.distance * 0.0008;
            }
            None => {}
        }
    }
}

impl ApplicationHandler for Viewer {
    fn resumed(&mut self, events: &ActiveEventLoop) {
        if self.screen.is_none() {
            match Screen::new(events, &self.characters, &self.props, self.quality) {
                Ok(screen) => self.screen = Some(screen),
                Err(error) => {
                    eprintln!("cannot open a window: {error}");
                    events.exit();
                }
            }
        }
    }

    fn window_event(&mut self, events: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => events.exit(),
            WindowEvent::RedrawRequested => self.frame(),
            WindowEvent::Resized(_) => {
                if let Some(screen) = &mut self.screen {
                    screen.resize();
                    screen.window.request_redraw();
                }
            }
            WindowEvent::Occluded(covered) => {
                self.covered = covered;
                if let Some(screen) = &self.screen {
                    screen.window.request_redraw();
                }
            }
            WindowEvent::KeyboardInput { event, .. } if event.state.is_pressed() && !event.repeat => {
                if let Key::Character(key) = event.logical_key {
                    self.key(&key.to_lowercase());
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                self.dragging = (state == ElementState::Pressed).then_some(button);
            }
            WindowEvent::CursorMoved { position, .. } => self.drag(position),
            WindowEvent::MouseWheel { delta, .. } => {
                let steps = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y,
                    MouseScrollDelta::PixelDelta(p) => p.y as f32 / 50.0,
                };
                self.distance = (self.distance * 0.9f32.powf(steps)).clamp(0.3, 20.0);
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, events: &ActiveEventLoop) {
        let now = Instant::now();
        if now >= self.ask_again {
            self.ask_again = now + ASK_AGAIN;
            if let Some(screen) = &self.screen {
                screen.window.request_redraw();
            }
        }
        events.set_control_flow(ControlFlow::WaitUntil(self.ask_again));
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let (animations, files): (Vec<String>, Vec<String>) =
        std::env::args().skip(1).partition(|file| file.ends_with(".vrma"));
    let (props, avatars): (Vec<String>, Vec<String>) =
        files.into_iter().partition(|file| file.ends_with(".glb") || file.ends_with(".gltf"));
    if avatars.is_empty() {
        return Err("usage: viewer avatar.vrm [more.vrm ...] [animation.vrma] [room.glb ...]".into());
    }
    let animation = match animations.first() {
        Some(file) => Some(Arc::new(Animation::from_slice(&std::fs::read(file)?)?)),
        None => None,
    };
    let mut characters = Vec::new();
    for (i, file) in avatars.iter().enumerate() {
        let gltf = Gltf::from_vec(std::fs::read(file)?)?;
        let mut vrm = Vrm::from_gltf(&gltf)?;
        vrm.warnings.iter().for_each(|w| eprintln!("warning: {w}"));
        vrm.nodes.placement.translation.x = (i as f32 - (avatars.len() - 1) as f32 / 2.0) * 0.9;
        vrm.expressions.blinking = Some(Blinking::default());
        if let Some(look_at) = &mut vrm.look_at {
            look_at.follow = Some(Follow::default());
        }
        let mut animator = Animator::new();
        match &animation {
            Some(animation) => animator.play(0, animation.clone(), Play::default()),
            None => {
                vrm.humanoid.set_rotation(Bone::LeftUpperArm, Quat::from_rotation_z(-1.2));
                vrm.humanoid.set_rotation(Bone::RightUpperArm, Quat::from_rotation_z(1.2));
            }
        }
        vrm.update(0.0);
        vrm.settle_springs();
        characters.push(Character { file: file.clone(), vrm, animator });
    }
    let now = Instant::now();
    let mut viewer = Viewer {
        characters,
        props,
        screen: None,
        scene: Scene::default(),
        see_through: false,
        show_physics: false,
        lines: Vec::new(),
        mood: 0,
        faded_from: (Lighting::default(), now),
        face: 0,
        quality: Quality::default(),
        yaw: 0.0,
        pitch: 0.0,
        distance: 3.8,
        target: Vec3::Y * 0.85,
        mouse: PhysicalPosition::default(),
        dragging: None,
        last_frame: now,
        ask_again: now,
        covered: false,
        counted: (0, now),
    };
    EventLoop::new()?.run_app(&mut viewer)?;
    Ok(())
}
