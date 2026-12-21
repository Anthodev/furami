import assert from "node:assert/strict";
import test from "node:test";

// Track only the cyan wingtip through the canvas layers, not redraws,
// propeller frames or changes in the scrolling background.
function canvas() {
  const target = {};
  const gradient = () => ({ addColorStop() {} });
  const brush = {
    canvas: target,
    save() {}, restore() {}, translate() {}, scale() {},
    createLinearGradient: gradient, createRadialGradient: gradient,
    clearRect() { target.tip = undefined; },
    fillRect(x, y) {
      if (this.fillStyle === "#b3f4ff") target.tip = [x, y];
    },
    drawImage(source, x, y, w = source.width, h = source.height) {
      if (!source.tip) return;
      const [u, v] = source.tip;
      target.tip = [Math.round(x + u * w / source.width), Math.round(y + v * h / source.height)];
    },
  };
  target.getContext = () => brush;
  return target;
}

globalThis.document = { createElement: canvas, addEventListener() {} };
globalThis.devicePixelRatio = 1;
globalThis.ResizeObserver = class { observe() {} };
globalThis.IntersectionObserver = class {
  constructor(callback) { this.observe = () => callback([{ isIntersecting: true }]); }
};
globalThis.cancelAnimationFrame = () => {};
const { runDemo } = await import("../src/flight.ts");

function sample(view, width, height, generated) {
  let tick;
  globalThis.requestAnimationFrame = callback => { tick = callback; return 1; };
  globalThis.matchMedia = query => ({ matches: width <= 820 && query.includes("max-width"), addEventListener() {} });
  const flight = Object.assign(canvas(), { clientWidth: width, clientHeight: height });
  const play = { classList: { toggle() {} }, setAttribute() {}, addEventListener() {} };
  const dock = { querySelector: key => key === ".play" ? play : { checked: generated } };
  runDemo({ querySelector: key => ({ ".flight": flight, ".dock": dock })[key] }, view);
  return Array.from({ length: 241 }, (_, i) => {
    tick(1000 + i * 1000 / 60);
    return flight.tip;
  });
}

function moves(poses) {
  return poses.slice(1).filter(([x, y], i) => x !== poses[i][0] || y !== poses[i][1]).length;
}

for (const [view, width, height] of [
  ["inline", 320, 180], ["inline", 576, 324],
  ["hero", 390, 880], ["hero", 1440, 900],
]) {
  test(`${view} at ${width}px: 2× moves the body between the same source poses`, t => {
    const source = sample(view, width, height, false);
    const generated = sample(view, width, height, true);
    t.diagnostic(`wingtip moves in 240 ticks: ${moves(source)} at 30, ${moves(generated)} at 60`);
    assert.equal(moves(source), 120);
    assert.ok(moves(generated) >= 230);
    for (let i = 0; i <= 240; i += 2) {
      assert.deepEqual(generated[i], source[i]);
      if (!i) continue;
      assert.deepEqual(source[i - 1], source[i - 2]);
      for (const axis of [0, 1]) {
        const midpoint = (source[i - 2][axis] + source[i][axis]) / 2;
        assert.ok(Math.abs(generated[i - 1][axis] - midpoint) <= 1);
      }
    }
  });
}
