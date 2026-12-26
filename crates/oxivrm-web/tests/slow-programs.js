// For pages in tests with WebGL. The software renderer cannot say whether a program is ready, unlike
// browsers with a graphics card. This says "not yet" a few times. `window.programs` counts those that were waited for.
window.programs = 0;
{
  const context = WebGL2RenderingContext.prototype;
  const { getExtension, getProgramParameter } = context;
  const COMPLETION_STATUS_KHR = 0x91b1;
  context.getExtension = function (name) {
    return name === "KHR_parallel_shader_compile" ? { COMPLETION_STATUS_KHR } : getExtension.call(this, name);
  };
  const asked = new WeakMap();
  context.getProgramParameter = function (program, what) {
    if (what !== COMPLETION_STATUS_KHR) return getProgramParameter.call(this, program, what);
    // Like browsers do then.
    if (this.isContextLost()) return null;
    asked.set(program, (asked.get(program) ?? 0) + 1);
    if (asked.get(program) < 4) return false;
    window.programs++;
    return getProgramParameter.call(this, program, this.LINK_STATUS);
  };
}
