// The ACES film curve as fitted by Stephen Hill, with the scale of 1 / 0.6 that is common on the web.
// It comes from other projects: keep THIRD-PARTY-NOTICES.md.
fn film(c: vec3f) -> vec3f {
  let to_film = mat3x3f(0.59719, 0.07600, 0.02840, 0.35458, 0.90834, 0.13383, 0.04823, 0.01566, 0.83777);
  let to_screen = mat3x3f(1.60475, -0.10208, -0.00327, -0.53108, 1.10813, -0.07276, -0.07367, -0.00605, 1.07602);
  let v = to_film * (c / 0.6);
  let a = v * (v + 0.0245786) - 0.000090537;
  let b = v * (0.983729 * v + 0.4329510) + 0.238081;
  return saturate(to_screen * (a / b));
}
