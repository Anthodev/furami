// Low-resolution layers keep the hard pixel edges at any viewport width.
type Brush = CanvasRenderingContext2D;
function layer(width: number, height: number) {
  const target = document.createElement('canvas');
  target.width = width;
  target.height = height;
  return target.getContext('2d')!;
}

const { floor, ceil, round, sin, cos, sqrt, PI, min, max } = Math;

function box(c: Brush, color: string, x: number, y: number, w = 1, h = 1) {
  c.fillStyle = color;
  c.fillRect(round(x), round(y), round(w), round(h));
}

function oval(c: Brush, color: string, x: number, y: number, rx: number, ry: number) {
  for (let j = -ry; j <= ry; j++) {
    const dx = round(rx * sqrt(1 - (j * j) / (ry * ry)));
    box(c, color, x - dx, y + j, 2 * dx + 1);
  }
}

// Scan-convert the hand-drawn polygon outlines without subpixel antialiasing.
function shape(c: Brush, color: string, points: number[]) {
  const ys = points.filter((_, n) => n % 2);
  const bottom = max(...ys);
  for (let y = min(...ys); y < bottom; y++) {
    const cuts: number[] = [];
    for (let j = 0; j < points.length; j += 2) {
      const k = (j + 2) % points.length;
      const y0 = points[j + 1], y1 = points[k + 1];
      if ((y0 <= y) === (y1 <= y)) continue;
      cuts.push(round(points[j] + (points[k] - points[j]) * (y - y0) / (y1 - y0)));
    }
    cuts.sort((a, b) => a - b);
    for (let j = 0; j < cuts.length; j += 2) box(c, color, cuts[j], y, cuts[j + 1] - cuts[j]);
  }
}

function star(c: Brush, x: number, y: number, size: number, color: string) {
  box(c, color, x - size, y, size * 2 + 1);
  box(c, color, x, y - size - 1, 1, 2 * size + 3);
  if (size > 2) box(c, color, x - 1, y - 1, 3, 3);
  box(c, '#fffce7', x, y);
}

function moon(c: Brush, x: number, y: number, r: number) {
  const light = c.createRadialGradient(x, y, r * .35, x, y, 2.5 * r);
  light.addColorStop(0, '#ffdcc8ea');
  light.addColorStop(.35, '#ff9eb97d');
  light.addColorStop(.64, '#ff8fb72b');
  light.addColorStop(1, '#ff8fb700');
  c.fillStyle = light;
  c.fillRect(x - 3 * r, y - 3 * r, 6 * r, 6 * r);
  oval(c, '#fff1c914', x, y, r + 8, r + 8);
  oval(c, '#ffeed523', x, y, r + 3, r + 3);
  oval(c, '#fff6db', x, y, r, r);
  for (let j = 0; j < r; j++) {
    const half = floor(sqrt(r * r - j * j));
    box(c, j > .78*r ? '#ffc3b1' : j > .48*r ? '#ffd5b9' : j > .22*r ? '#ffe4c5' : '#ffedcf', x - half, y + j, half * 2 + 1);
  }
  for (const [dx, dy, size] of [[-.58,-.32,.16],[-.37,-.47,.07],[-.57,.14,.08],[.38,.23,.17],[.57,.08,.08],[.6,.4,.06],[-.21,.65,.1]]) {
    const a = round(size * r);
    oval(c, '#ffb9ad45', x + dx*r, y + dy*r, a, max(1, round(a*.72)));
  }
}

// Each bank has a sunlit lip, an angular shadow and long wind-swept wisps.
function cloud(c: Brush, x: number, y: number, scale: number, far = false) {
  const colors = far ? ['#ffd0bb','#ffa7b5','#dc82b6','#b070bf'] : ['#ffc4c4','#e098cf','#896ad2','#6556b2'];
  c.save();
  c.translate(round(x), round(y));
  c.scale(scale, scale);
  const lobes = [[-34,0,9,3],[-24,-1,9,6],[-15,-4,8,7],[-7,-9,10,9],[3,-8,12,12],[12,-5,9,8],[21,-2,7,5],[29,-1,9,4],[38,0,6,2]];
  for (let i=0; i<3; i++) {
    for (const [cx,cy,rx,ry] of lobes) {
      oval(c, colors[i], cx + i * 2, cy + i * 2, rx, ry);
    }
  }
  shape(c, colors[3], [-40,4, -22,3, -18,-1, -8,-1, -4,-4, 8,-4, 11,0, 24,0, 29,3, 44,4, 61,6, 40,7, 24,9, -15,8, -20,6, -45,6]);
  box(c, colors[1], -61, 2, 35);
  box(c, colors[2], 29, 4, 33);
  box(c, colors[2], -38, 9, 21);
  box(c, colors[3], -12, 11, 42);
  c.restore();
}

function pine(c: Brush, x: number, y: number, height: number, color: string) {
  box(c, color, x - 1, y - height, 2, height + 1);
  for (let j = 1; j < 5; j++) {
    const r = max(1, round(height * (.032 + j * .037)));
    const base = round(y - height * (1 - j * .192));
    const tip = round(base - height * (.15 + j * .06));
    shape(c, color, [x,tip, x+r,base, x+2,base-1, x,base+1, x-r,base+1]);
    box(c, color, x-r-1, base, 2);
  }
}

function citadel(c: Brush, x: number, y: number, scale: number) {
  c.save();
  c.translate(x,y);
  c.scale(scale,scale);
  const stone = '#594591', shade = '#39357c', edge = '#8c67b3';
  shape(c, stone, [-34,0,-13,-10, 23,-7, 35,1, 28,7, 24,8, 21,14, 14,12, 9,20, 5,18, 1,32, -4,18, -9,21, -19,10, -26,10]);
  shape(c, shade, [-17,3, 23,1, 31,4, 24,8, 18,13, 14,12, 9,20, 5,18, 1,32, -4,18, -9,21]);
  for (const [tx,ty,w] of [[11,-23,10],[-18,-20,7],[-9,-33,9],[0,-44,8],[8,-17,9],[20,-14,6]]) {
    box(c, stone, tx,ty,w,-ty);
    box(c, edge, tx,ty,2,-ty);
    box(c, shade, tx+w-3,ty,3,-ty);
    shape(c, shade, [tx-2,ty,tx+floor(w/2),ty-w-6,tx+w+2,ty]);
    shape(c, '#b678b8', [tx-2,ty,tx+floor(w/2),ty-w-6,tx+1,ty]);
    for (let j = ty + 2; j < -3; j += 6) box(c, '#ffd4a9', tx+3, j, 1, 2);
  }
  box(c, shade, 4,-66,1,12);
  shape(c, '#fc956e', [4,-66,-8,-65,-5,-63,-9,-61,4,-62]);
  box(c, '#464386', -32,-2,65,4);
  for (const xx of [-27,-21,28]) pine(c, xx, 0, 13 + xx%4, shade);
  for (const xx of [-23,-21,15]) {
    box(c, '#82beee', xx,2,2,21);
    box(c, '#afd7ff', xx,2,1,17);
    box(c, '#8bc0f6a0', xx,23,2,7);
    box(c, '#a7d7ff70', xx,31,1,10);
  }
  c.restore();
}

type View = 'hero' | 'valley' | 'inline';

function landscape(width: number, height: number, mobile: boolean, view: View) {
  const still = view === 'valley', inline = view === 'inline';
  const unit = max(1.65, min(width / 490, height / (still ? 185 : 260), 3.8));
  // Scale a fixed 16:9 world as a whole in the inset, keeping the racer a quarter of its width.
  const w = inline ? 352 : round(width / unit), h = inline ? 198 : round(height / unit);
  const strip = min(height * .53, max(415, width * .71), 520) / unit;
  const horizon = round(still ? h * .84 : mobile ? h - strip * .46 : h * .72);
  const moonX = round(w * (still ? .83 : mobile ? .71 : .742));
  const moonY = round(still ? h * .62 : mobile ? h - strip * .797 : h * .345);
  const radius = round(still ? min(h*.095, w*.065) : mobile ? strip * .125 : min(w * .106, h * .151));
  const sky = layer(w,h);
  const gradient = sky.createLinearGradient(0,0,0,horizon);
  gradient.addColorStop(0, '#19183e');
  gradient.addColorStop(mobile ? .52 : .33, '#383782');
  gradient.addColorStop(mobile ? .72 : .6, '#6953bd');
  gradient.addColorStop(.83, '#ae74cb');
  gradient.addColorStop(.95, '#ff9daa');
  gradient.addColorStop(1, '#ffcca8');
  sky.fillStyle = gradient;
  sky.fillRect(0,0,w,h);
  let seed = 907;
  const random = () => (seed = seed * 16807 % 2147483647) / 2147483647;
  for (let n = 0; n < w*h/420; n++) {
    const x = random()*w, y = random()*horizon*.97;
    if (x < w*.5 && random() < .6) continue;
    box(sky, ['#dfdeff69','#ffe0d8bd','#c7caff4a'][n%3], x, y);
  }
  for (const [x,y,size] of [[.06,.21,1],[.3,.15,1],[.48,.35,2],[.6,.56,1],[.845,.28,2],[.9,.54,3],[.545,.19,1],[.65,.32,1],[.94,.18,1],[.39,.9,1]]) {
    star(sky, round(x*w),round(horizon*y),size,'#ffe8cd');
  }
  for (const [x,y,length] of [[.62,.26,38],[.94,.32,23],[.5,.51,18]]) {
    const base = mobile ? moonY - 25 : horizon*y;
    for (let j=0;j<length;j++) {
      sky.globalAlpha = 1 - j/length;
      box(sky, '#ffe2e2', x*w + j, base - .48*j);
    }
    sky.globalAlpha = 1;
  }
  moon(sky,moonX,moonY,radius);
  // Keep the moon visible between banks, even in portrait.
  cloud(sky, moonX - radius * 1.27, moonY + radius * .7, radius/52);
  cloud(sky, moonX + radius * 1.33, moonY + radius * .52, radius/56);
  cloud(sky, w * .97, moonY - radius*.06, .65);
  cloud(sky, w * .45, moonY + radius * 1.2, .54);
  for (let j=0; j < 50; j++) {
    box(sky, '#ffe1cd59', random()*w, horizon - random()*38, 3 + random()*21);
  }
  for (let x = -25; x < w + 35; x += 55) cloud(sky, x, horizon - 7 - random()*13, .47 + random()*.48, true);
  if (!still) {
    citadel(sky, round(w * (inline ? .9 : mobile ? .13 : .946)), horizon - (mobile ? 20 : 26), mobile ? .68 : .89);
    if (!mobile) citadel(sky, round(w * (inline ? .24 : .547)), horizon-13, .46);
  }
  const scenery: {tile: HTMLCanvasElement; speed: number}[] = [];
  // Wrap the layers precisely so their period never depends on screen refresh.
  function ridge(color: string, lit: string, depth: number, amp: number, speed: number, tree = 0) {
    const c = layer(w,h);
    const n = max(6, floor(w / (tree ? 30 : 44)));
    const peaks = Array.from({length: n}, () => random());
    for (let x=0;x<w;x++) {
      const i = floor(x*n/w), f = (x*n/w) - i;
      const p = peaks[i], q = peaks[(i+1)%n];
      const rise = amp*(.2+.8*(p + (q-p)*f));
      const y = round(horizon + depth - rise + 1.5*sin(18*PI*x/w) + random()*1.5);
      box(c, color, x,y,1,h-y);
      if (!tree && p<q) box(c, lit, x,y,1,1+random()*3+f*7);
      if (tree && x%4===0) {
        const size = round(tree*(.15+random()*.85));
        pine(c, x,y+3,size,color);
        if (x < tree) pine(c, x+w,y+3,size,color);
        if (x > w-tree) pine(c, x-w,y+3,size,color);
      }
    }
    scenery.push({tile:c.canvas,speed});
  }
  const lower = h - horizon;
  ridge('#9863b6','#e993bb',12,26,.065);
  ridge('#7355ab','#ac75c6',22,28,.16);
  const fog = layer(w,h);
  for (let x=-20;x<=w+28;x+=48) cloud(fog, x,horizon+12+random()*6,.58+random()*.34);
  scenery.push({tile:fog.canvas,speed:.28});
  ridge('#423f83','#8072bc',lower*.49,lower*.48,.52,12);
  ridge('#27265b','',lower*.84,lower*.48,1,25);
  ridge('#15162f','',lower*1.08,lower*.35,2,46);
  return {w,h,sky:sky.canvas,scenery, horizon, strip, view};
}

// A tiny scarf-wearing aviator and the single-engine sunset racer.
function racer() {
  const c = layer(91,46);
  const ink = '#261a46', cream = '#fff2ce', dark = '#81304d', orange = '#ff7142';
  const draw = (color: string, ...points: number[]) => shape(c,color,points);
  // Far wing
  draw(ink, 36,21, 21,6, 34,6, 55,20);
  draw('#d24a49', 39,20, 25,8, 33,8, 51,20);
  draw(cream, 33,15, 29,11, 37,11, 42,15);
  // Flight jacket, ears and face
  box(c,ink,39,13,16,10);
  box(c,'#494179',42,14,9,7);
  draw(ink, 34,5, 34,0, 37,0, 41,4, 48,4, 52,0, 54,0, 54,8, 57,10, 57,15, 53,19, 40,19, 34,14);
  draw('#b8adf6', 36,3, 41,6, 49,6, 52,3, 52,9, 55,10, 55,14, 52,17, 40,17, 36,13);
  box(c,'#e191ba',37,5,2,3);
  box(c,cream,40,9,12,8);
  box(c,cream,50,12,5,3);
  box(c,ink,46,10,2,4);
  box(c,ink,52,10,2,3);
  box(c,ink,50,14,2);
  box(c,'#fa9d8b',42,14,3);
  box(c,'#534282',35,9,5,5);
  box(c,'#ffe0b0',36,9,3,3);
  box(c,ink,37,17,13,4);
  box(c,'#ff5539',38,17,11,3);
  box(c,'#ffc584',40,17,9);
  // Windshield
  draw(ink, 55,21, 56,10, 61,10, 67,20);
  draw('#83d7f6', 57,19, 58,11, 60,11, 65,19);
  draw('#fff7df', 59,12, 61,13, 61,17, 59,16);
  // Rudder, fuselage, cream pinstripe and elevator
  draw(ink, 2,8, 13,8, 24,19, 58,19, 62,16, 75,16, 81,20, 81,30, 75,34, 69,36, 44,36, 8,26);
  draw(orange, 5,10, 12,10, 23,21, 61,21, 64,18, 74,18, 79,22, 79,29, 72,33, 45,33, 10,25);
  draw('#ffac66', 7,10, 12,10, 23,21, 61,21, 64,18, 73,18, 77,21, 63,21, 53,24, 17,22);
  draw(cream, 8,17, 6,13, 15,13, 19,17);
  draw(cream, 10,22, 47,25, 62,23, 68,19, 73,19, 66,25, 55,29, 41,29, 10,24);
  draw('#c83748', 18,26, 49,31, 69,29, 76,30, 72,33, 47,34);
  draw(dark, 32,30, 66,33, 73,32, 68,35, 44,35);
  draw(ink, 0,26, 7,22, 22,22, 19,25, 8,28, 0,28);
  draw('#fc6451', 3,26, 10,23, 19,23, 9,26);
  // Engine cowling, grille and propeller hub
  box(c,ink,73,18,2,14);
  box(c,cream,71,18,2,15);
  box(c,dark,75,27,4,3);
  for(let i=0;i<3;i++) box(c, dark, 63+3*i, 25, 2, 3);
  box(c,ink,80,22,6,7);
  box(c,ink,86,24,3,3);
  box(c,'#ffca73',80,23,5,4);
  box(c,'#ff7b5a',85,24,2,3);
  // Near wing, striping and navigation light
  draw(ink, 45,26, 63,26, 63,29, 39,44, 21,44, 21,40);
  draw('#b63850', 46,28, 60,28, 39,42, 24,42);
  draw(orange, 46,27, 60,27, 37,40, 25,40);
  draw('#ffbc77', 46,27, 58,27, 54,29, 43,29);
  draw(cream, 35,34, 49,34, 43,37, 30,37);
  box(c,'#b3f4ff',23,40,4,2);
  return c.canvas;
}

type World = ReturnType<typeof landscape>;
function paintScenery(c: Brush, scene: World, frame: number) {
  const {w,h,sky,scenery} = scene;
  c.imageSmoothingEnabled = false;
  c.drawImage(sky,0,0);
  for (const {tile,speed} of scenery) {
    const offset = floor(frame * speed) % w;
    c.drawImage(tile,-offset,0);
    if (offset > 0) c.drawImage(tile,w-offset,0);
  }
  if (scene.view === 'valley') return;
  for (let j=0;j<20;j++) {
    const bx = w - (j*79 + frame*(1.55+j%3*.55)) % (w+25);
    const by = h*(.75 + (j*47%25)/100) + sin(frame*.03+j)*3;
    box(c, j%3 ? '#ffd1a995' : '#d8d1ff80',bx,by,2+j%6);
  }
}

// Assemble the moving parts on one pixel grid so they never slip against the body.
const ship = racer();
const wake = 108;
function paintRacer(c: Brush, frame: number) {
  c.clearRect(0,0,c.canvas.width,c.canvas.height);
  const x = wake, y = 0;
  // A wind trail provides a visible cadence cue even on a small display.
  for (let j = 0; j < 31; j++) {
    const a = (j*23 + frame*1.65) % 115;
    const spread = ((j*31)%17-8) * (a/60+.32);
    c.globalAlpha = (1 - a/115)*.86;
    box(c, j%3 ? '#ffddba' : '#ffeaf1', x + 7 - a, y + 24 + spread + sin(frame*.1-a*.22)*2, 2+j%7);
  }
  c.globalAlpha = 1;
  for (let i=0;i<30;i++) {
    const yy = y+17+round(sin(i*.32-frame*.14)*2) - floor(i*.14);
    box(c,'#58204d',x+38-i,yy-1,1,6);
    box(c,'#ff6544',x+38-i,yy,1,4);
    box(c,'#ffb273',x+38-i,yy);
  }
  const blade = (frame % 8) * PI / 8;
  oval(c,'#fff7ef47',x+82,y+25,3,18);
  for (let i=-18; i<=18; i++) {
    box(c, Math.abs(i)>14 ? '#ffe19f' : '#fff3ecbe', x+81+i*.17*sin(blade), y+25+i*cos(blade), 2);
  }
  c.drawImage(ship,x,y);
}

function position(scene: World, frame: number, mobile: boolean) {
  const { w, h, strip, view } = scene;
  const inline = view === 'inline';
  const cx = w * (inline ? .52 : mobile ? .55 : .765);
  const cy = mobile ? h - strip*.665 : h*.515;
  // A shallow figure eight: climb or dive through each horizontal turn.
  // Limit the hero's sweep to the open sky beside (or below) the copy.
  const dx = inline ? 54 : mobile ? max(0, min(36, w*.42 - 47)) : 36;
  const dy = inline ? 22 : 16;
  // Keep the 30 Hz originals and their 2× midpoints fractional until compositing.
  const from = frame - frame % 2;
  const between = (speed: number) => frame % 2
    ? (sin(from*speed) + sin((from+2)*speed)) / 2 : sin(from*speed);
  return {
    x: cx + dx * between(.031),
    y: cy + dy * between(.062),
  };
}

export function runDemo(root: HTMLElement, view: 'hero' | 'inline') {
  const flight = root.querySelector<HTMLCanvasElement>('.flight')!;
  const valley = root.querySelector<HTMLCanvasElement>('.valley');
  const dock = root.querySelector<HTMLElement>('.dock')!;
  const button = dock.querySelector<HTMLButtonElement>('.play')!;
  const rate = dock.querySelector<HTMLInputElement>('input[value="60"]')!;
  const calm = matchMedia('(prefers-reduced-motion: reduce)');
  const narrow = matchMedia('(max-width: 820px)');
  const mobile = () => view === 'hero' && narrow.matches;
  const c = flight.getContext('2d');
  const bottom = valley?.getContext('2d');
  if (!c || (valley && !bottom)) return;
  let visible = false, paused = calm.matches, lastTime = 0, elapsed = 0;
  let request = 0, previous = -1;
  const racerLayer = layer(wake + ship.width, ship.height);
  let scene: World;
  let backdrop: Brush;

  function resizeFlight() {
    const {clientWidth: width, clientHeight: height} = flight;
    if (!width || !height) return;
    if (!scene || view === 'hero') {
      scene = landscape(width,height,mobile(),view);
      backdrop = layer(scene.w,scene.h);
    }
    // Only the final composite needs display resolution. Bound the backing
    // store on high-DPI screens and keep the scenery at its original size.
    const density = min(devicePixelRatio, 2, sqrt(2_100_000 / (width * height)));
    flight.width = round(width * density);
    flight.height = round(height * density);
    c!.imageSmoothingEnabled = false;
    previous = -1;
    render();
  }
  function render() {
    const tick = round(elapsed * .06);
    const frame = rate.checked ? tick : tick - tick % 2;
    if (!scene || frame === previous) return;
    paintScenery(backdrop,scene,frame);
    paintRacer(racerLayer,frame);
    const {x,y} = position(scene,frame,mobile());
    const sx = flight.width / scene.w, sy = flight.height / scene.h;
    c!.drawImage(backdrop.canvas,0,0,flight.width,flight.height);
    c!.drawImage(racerLayer.canvas,round((x-44-wake)*sx),round((y-23)*sy),
      round(racerLayer.canvas.width*sx),round(racerLayer.canvas.height*sy));
    previous = frame;
  }
  function animate(time: number) {
    if (lastTime) elapsed += min(100, time-lastTime);
    lastTime = time;
    render();
    request = requestAnimationFrame(animate);
  }
  function sync() {
    cancelAnimationFrame(request);
    lastTime = 0;
    if (!paused && visible && !document.hidden) request = requestAnimationFrame(animate);
    button.classList.toggle('paused',paused);
    button.title = paused ? 'Play demo' : 'Pause demo';
    button.setAttribute('aria-label', button.title);
  }
  resizeFlight();
  const observer = new ResizeObserver(entries => {
    for (const {target} of entries) {
      if (target === flight) {
        resizeFlight();
      } else if (valley && bottom && valley.clientWidth && valley.clientHeight) {
        const still = landscape(valley.clientWidth,valley.clientHeight,mobile(),'valley');
        valley.width = still.w;
        valley.height = still.h;
        paintScenery(bottom,still,0);
      }
    }
  });
  observer.observe(flight);
  if (valley) observer.observe(valley);
  new IntersectionObserver(([entry]) => {
    visible = entry.isIntersecting;
    sync();
  }).observe(flight);
  dock.hidden = false;
  button.addEventListener('click', () => { paused = !paused; sync(); });
  calm.addEventListener('change', () => { if (calm.matches) { paused = true; sync(); } });
  document.addEventListener('visibilitychange',sync);
  sync();
}
