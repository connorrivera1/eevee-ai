import * as THREE from "three";
import { OrbitControls } from "three/addons/controls/OrbitControls.js";
import { EffectComposer } from "three/addons/postprocessing/EffectComposer.js";
import { RenderPass } from "three/addons/postprocessing/RenderPass.js";
import { UnrealBloomPass } from "three/addons/postprocessing/UnrealBloomPass.js";
import { ShaderPass } from "three/addons/postprocessing/ShaderPass.js";
import type { EeveeVisualState } from "./types";
import { STATE_VISUAL_PROFILES } from "./stateVisuals";
import {
  advanceFrameBudget,
  sampleCoreKinetics,
  targetFrameRateForState,
} from "./sceneKinetics";
import {
  CORTEX_AXONS,
  CORTEX_REGIONS,
  type CortexRegionSample,
} from "./cortexRegions";

/** Where a region's HUD chip should sit, in container pixels. */
export interface CortexRegionProjection {
  id: string;
  x: number;
  y: number;
  /** 1 when the region faces the camera, 0 when it is behind the mass. */
  facing: number;
  /** Camera distance, used to stack overlapping chips front to back. */
  depth: number;
}

export interface CortexSceneApi {
  /** Rotate the camera around the cortex by the given angles (radians). */
  rotateBy(deltaTheta: number, deltaPhi: number): void;
  /** Multiply the camera distance by `factor` (<1 zooms in, >1 zooms out). */
  zoomBy(factor: number): void;
  zoomIn(): void;
  zoomOut(): void;
  resetView(): void;
  setVisualState(state: EeveeVisualState): void;
  /** Feed live assistant-voice amplitude (0..1) into the core pulse. */
  setAudioLevel(level: number): void;
  /** Push the live per-region readings driving neuron count and firing. */
  setRegionSamples(samples: readonly CortexRegionSample[]): void;
  /** Receive HUD anchor positions without making the full application rerender. */
  onProjections(
    listener: (projections: CortexRegionProjection[]) => void,
  ): () => void;
  dispose(): void;
}

const HOME_POSITION = new THREE.Vector3(0.34, 0.18, 5.45);
const MIN_DISTANCE = 2.6;
const MAX_DISTANCE = 16;
const PROJECTION_INTERVAL_MS = 66;
const MAX_RENDER_PIXEL_RATIO = 1.25;
/** Resting size of the whole mass, before any state deformation. */
const CORTEX_SCALE = 1.08;
/** Longest local synapse, in cortex units. Longer hops are dropped. */
const MAX_SYNAPSE_LENGTH = 0.26;
/** How far outside its cluster a region's HUD chip is anchored. */
const LABEL_STANDOFF = 1.5;

/** Deterministic noise so the cortex is the same organ on every launch. */
function createRandom(seed: number): () => number {
  let state = seed >>> 0;
  return () => {
    state = (state + 0x6d2b79f5) >>> 0;
    let t = state;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

function gaussian(random: () => number): number {
  let u = 0;
  let v = 0;
  while (u === 0) u = random();
  while (v === 0) v = random();
  return Math.sqrt(-2 * Math.log(u)) * Math.cos(2 * Math.PI * v);
}

const NEURON_VERTEX_SHADER = `
  attribute vec3 aColor;
  attribute float aRank;
  attribute float aSeed;
  attribute float aActive;
  attribute float aBright;
  uniform float uTime;
  // World-space diameter of one point, projected with the usual perspective
  // scale so a neuron keeps its physical size instead of its pixel size.
  uniform float uSize;
  uniform float uScale;
  varying vec3 vColor;
  varying float vAlpha;
  void main() {
    float lit = step(aRank, aActive);
    float twinkle = 0.66 + 0.34 * sin(uTime * (1.05 + aSeed * 2.7) + aSeed * 19.0);
    vAlpha = mix(0.07, 0.42 + 0.78 * aBright * twinkle, lit);
    vColor = aColor;
    vec4 mv = modelViewMatrix * vec4(position, 1.0);
    float depth = max(0.05, -mv.z);
    gl_PointSize = clamp(
      uSize * (0.7 + aBright * 0.5 + (1.0 - aRank) * 0.4) * uScale / depth,
      1.0,
      26.0
    );
    gl_Position = projectionMatrix * mv;
  }
`;

const NEURON_FRAGMENT_SHADER = `
  varying vec3 vColor;
  varying float vAlpha;
  void main() {
    vec2 offset = gl_PointCoord - vec2(0.5);
    float radiusSquared = dot(offset, offset);
    if (radiusSquared > 0.25) discard;
    float falloff = exp(-radiusSquared * 11.0);
    gl_FragColor = vec4(vColor * (0.85 + falloff * 0.95), vAlpha * falloff);
  }
`;

const WIRE_VERTEX_SHADER = `
  attribute vec3 aColor;
  attribute float aBright;
  attribute float aSeed;
  uniform float uTime;
  uniform float uOpacity;
  varying vec3 vColor;
  varying float vAlpha;
  void main() {
    float shimmer = 0.62 + 0.38 * sin(uTime * (0.8 + aSeed * 2.2) + aSeed * 23.0);
    vColor = aColor;
    vAlpha = uOpacity * (0.18 + 0.82 * aBright * shimmer);
    gl_Position = projectionMatrix * modelViewMatrix * vec4(position, 1.0);
  }
`;

const WIRE_FRAGMENT_SHADER = `
  varying vec3 vColor;
  varying float vAlpha;
  void main() {
    gl_FragColor = vec4(vColor, vAlpha);
  }
`;

const FILAMENT_VERTEX_SHADER = `
  attribute vec3 aColor;
  attribute float aT;
  attribute float aSeed;
  uniform float uTime;
  uniform float uEnergy;
  varying vec3 vColor;
  varying float vAlpha;
  void main() {
    // A crest of light runs outward along every filament, so the cortex reads
    // as discharging rather than as a static starburst.
    float phase = fract(uTime * (0.16 + aSeed * 0.2) + aSeed);
    float crest = exp(-pow((aT - phase) * 3.0, 2.0) * 3.2);
    float taper = pow(1.0 - aT, 1.35);
    vColor = aColor;
    vAlpha = uEnergy * taper * (0.14 + 2.8 * crest);
    gl_Position = projectionMatrix * modelViewMatrix * vec4(position, 1.0);
  }
`;

export function createCortexScene(container: HTMLElement): CortexSceneApi {
  const width = Math.max(1, container.clientWidth);
  const height = Math.max(1, container.clientHeight);
  const random = createRandom(0x5f1d4a);

  const scene = new THREE.Scene();
  const camera = new THREE.PerspectiveCamera(52, width / height, 0.1, 400);
  camera.position.copy(HOME_POSITION);

  const renderer = new THREE.WebGLRenderer({
    antialias: true,
    powerPreference: "high-performance",
  });
  renderer.setPixelRatio(Math.min(window.devicePixelRatio, MAX_RENDER_PIXEL_RATIO));
  renderer.setSize(width, height);
  renderer.setClearColor(0x000000, 1);
  renderer.toneMapping = THREE.ACESFilmicToneMapping;
  renderer.toneMappingExposure = 1.06;
  container.appendChild(renderer.domElement);

  /** Perspective point-size scale: half the drawing buffer over tan(fov/2). */
  function pointScale(): number {
    const bufferHeight = renderer.domElement.height;
    return (
      bufferHeight
      / (2 * Math.tan(THREE.MathUtils.degToRad(camera.fov) / 2))
    );
  }

  const composer = new EffectComposer(renderer);
  const renderPass = new RenderPass(scene, camera);
  composer.addPass(renderPass);

  // Only genuinely hot pixels bloom, so the mass keeps its individual neurons
  // instead of melting into one lamp. RADIUS is the lever that does that work,
  // not strength: radius sets how far each hot pixel's halo spreads, so once it
  // is wide enough for neighbouring neurons' halos to meet, the cluster reads
  // as one glowing blob however far strength comes down. Bring radius in first
  // (0.58 -> 0.32) and strength then only decides how hard the hot ones bloom.
  const bloom = new UnrealBloomPass(
    new THREE.Vector2(width, height),
    0.34, // strength
    0.32, // radius
    0.34, // threshold
  );
  composer.addPass(bloom);

  // The grade pass used to be a lens simulation: a per-channel chromatic
  // offset (three texture fetches), film grain, and a smooth elliptical
  // vignette. All three were photographic tells — the frame pretending to be
  // something a camera shot. The cockpit is a lattice, so the frame's edge is
  // now a LATTICE event: the mass dissolves cell by cell into the same
  // hexagonal grid --lattice draws in CSS.
  //
  // Deleting the grain also fixed a latent bug worth remembering: it hashed
  // `sin(dot(vUv * uTime, ...))`. uTime multiplies the hash's input frequency,
  // so the pattern got finer every second without bound; past roughly twenty
  // minutes of uptime the sine aliased against the pixel grid and the "grain"
  // froze into a fixed moiré. A time-varying hash must offset its input, never
  // scale it.
  const gradePass = new ShaderPass({
    uniforms: {
      tDiffuse: { value: null },
      // Only the RATIO is read, so device pixel ratio is deliberately not
      // folded in — the cells must stay the same apparent size on a retina
      // panel as on a 1x one.
      uResolution: { value: new THREE.Vector2(width, height) },
      uDissolve: { value: 0.58 },
    },
    vertexShader: `
      varying vec2 vUv;
      void main() {
        vUv = uv;
        gl_Position = projectionMatrix * modelViewMatrix * vec4(position, 1.0);
      }
    `,
    fragmentShader: `
      uniform sampler2D tDiffuse;
      uniform vec2 uResolution;
      uniform float uDissolve;
      varying vec2 vUv;

      /** Hex rows across the frame's short axis. Tuned against --lattice. */
      const float CELLS = 24.0;
      /** Pointy-top hex spacing: one wide, sqrt(3) tall. */
      const vec2 HEX = vec2(1.0, 1.7320508);

      // Two interleaved rectangular lattices, offset by half a cell; whichever
      // centre is nearer is the hexagon this fragment belongs to. Exact, and
      // it avoids axial-coordinate rounding with its cube-round fix-up step.
      vec2 hexCentre(vec2 p) {
        vec2 a = mod(p, HEX) - HEX * 0.5;
        vec2 b = mod(p - HEX * 0.5, HEX) - HEX * 0.5;
        return dot(a, a) < dot(b, b) ? p - a : p - b;
      }

      // Stable per-cell hash. Input is bounded (cell centres never leave the
      // frame), which is exactly what the deleted grain got wrong.
      float cellHash(vec2 p) {
        return fract(sin(dot(p, vec2(21.983, 78.233))) * 43758.5453);
      }

      void main() {
        vec3 color = texture2D(tDiffuse, vUv).rgb;

        // Aspect-corrected so cells stay hexagons, not stretched lozenges.
        float aspect = uResolution.x / max(uResolution.y, 1.0);
        vec2 centred = vec2((vUv.x - 0.5) * aspect, vUv.y - 0.5);
        // The falloff is sampled at the cell CENTRE, not at the fragment, so
        // every fragment inside one hexagon gets the same value: the mass
        // steps down the lattice in discrete cells instead of fading on a
        // smooth ramp. That quantisation is the whole point of the pass.
        vec2 cell = hexCentre(centred * CELLS) / CELLS;
        float radius = length(cell);
        // Half a cell of jitter on the threshold, so the boundary frays into
        // the grid rather than reading as one clean hexagonal ring.
        float edge = uDissolve + (cellHash(cell * 96.0) - 0.5) * 0.09;
        // Still a black falloff, and still there for the same reason the old
        // vignette was: the HUD has to stay legible over the cortex mass.
        color *= 1.0 - smoothstep(edge, edge + 0.34, radius) * 0.72;

        // No invert (owner, 2026-08-03): black is the canvas, so the scene
        // is composited the way it is actually built — additive-style
        // bright-on-black. A warm bias on the highlights ties the mass to
        // the cockpit's amethyst without touching the regions' own hues.
        color += vec3(0.018, 0.000, 0.038) * smoothstep(0.10, 0.75, length(color));
        gl_FragColor = vec4(color, 1.0);
      }
    `,
  });
  composer.addPass(gradePass);

  const controls = new OrbitControls(camera, renderer.domElement);
  controls.enableDamping = true;
  controls.dampingFactor = 0.05;
  controls.minDistance = MIN_DISTANCE;
  controls.maxDistance = MAX_DISTANCE;
  controls.minPolarAngle = Math.PI * 0.1;
  controls.maxPolarAngle = Math.PI * 0.9;
  controls.zoomSpeed = 1.05;
  controls.enablePan = false;

  const cortex = new THREE.Group();
  scene.add(cortex);

  // ═══════════════════════════════════════════════
  // NEURONS — one gaussian cluster per subsystem
  // ═══════════════════════════════════════════════
  const regionCount = CORTEX_REGIONS.length;
  const totalNeurons = CORTEX_REGIONS.reduce(
    (sum, region) => sum + region.capacity,
    0,
  );
  const neuronPositions = new Float32Array(totalNeurons * 3);
  const neuronColors = new Float32Array(totalNeurons * 3);
  const neuronRank = new Float32Array(totalNeurons);
  const neuronSeed = new Float32Array(totalNeurons);
  const neuronActive = new Float32Array(totalNeurons);
  const neuronBright = new Float32Array(totalNeurons);
  const regionOffsets: number[] = [];
  const regionColorObjects = CORTEX_REGIONS.map(
    (region) => new THREE.Color(region.hex),
  );
  /** Point indices per region, used when wiring local synapses. */
  const regionPointIndices: number[][] = [];

  let cursor = 0;
  for (let regionIndex = 0; regionIndex < regionCount; regionIndex += 1) {
    const region = CORTEX_REGIONS[regionIndex];
    const color = regionColorObjects[regionIndex];
    regionOffsets.push(cursor);
    const indices: number[] = [];
    for (let n = 0; n < region.capacity; n += 1) {
      const index = cursor + n;
      // A slightly flattened cluster reads as cortical tissue rather than a ball.
      const spread = region.spread;
      neuronPositions[index * 3] =
        region.anchor[0] + gaussian(random) * spread;
      neuronPositions[index * 3 + 1] =
        region.anchor[1] + gaussian(random) * spread * 0.82;
      neuronPositions[index * 3 + 2] =
        region.anchor[2] + gaussian(random) * spread;
      // Colour drifts a little inside a region so the mass is not flat.
      const tint = 0.78 + random() * 0.34;
      neuronColors[index * 3] = Math.min(1, color.r * tint);
      neuronColors[index * 3 + 1] = Math.min(1, color.g * tint);
      neuronColors[index * 3 + 2] = Math.min(1, color.b * tint);
      neuronRank[index] = n / region.capacity;
      neuronSeed[index] = random();
      neuronActive[index] = region.baseNeurons / region.capacity;
      neuronBright[index] = 0.5;
      indices.push(index);
    }
    regionPointIndices.push(indices);
    cursor += region.capacity;
  }

  const neuronGeometry = new THREE.BufferGeometry();
  neuronGeometry.setAttribute(
    "position",
    new THREE.BufferAttribute(neuronPositions, 3),
  );
  neuronGeometry.setAttribute("aColor", new THREE.BufferAttribute(neuronColors, 3));
  neuronGeometry.setAttribute("aRank", new THREE.BufferAttribute(neuronRank, 1));
  neuronGeometry.setAttribute("aSeed", new THREE.BufferAttribute(neuronSeed, 1));
  const neuronActiveAttribute = new THREE.BufferAttribute(neuronActive, 1);
  const neuronBrightAttribute = new THREE.BufferAttribute(neuronBright, 1);
  neuronGeometry.setAttribute("aActive", neuronActiveAttribute);
  neuronGeometry.setAttribute("aBright", neuronBrightAttribute);

  const neuronMaterial = new THREE.ShaderMaterial({
    uniforms: {
      uTime: { value: 0 },
      uSize: { value: 0.019 },
      uScale: { value: pointScale() },
    },
    vertexShader: NEURON_VERTEX_SHADER,
    fragmentShader: NEURON_FRAGMENT_SHADER,
    transparent: true,
    depthWrite: false,
    blending: THREE.AdditiveBlending,
  });
  const neurons = new THREE.Points(neuronGeometry, neuronMaterial);
  cortex.add(neurons);

  // ═══════════════════════════════════════════════
  // GLIA — unlit supporting tissue that gives the mass its body
  // ═══════════════════════════════════════════════
  // Deliberately separate from the neuron buffer: these are never counted in a
  // region's printed neuron total, they only stop the cortex looking hollow.
  const gliaCount = 2600;
  const gliaPositions = new Float32Array(gliaCount * 3);
  const gliaColors = new Float32Array(gliaCount * 3);
  const gliaRank = new Float32Array(gliaCount);
  const gliaSeed = new Float32Array(gliaCount);
  const gliaActive = new Float32Array(gliaCount).fill(1);
  const gliaBright = new Float32Array(gliaCount);
  for (let index = 0; index < gliaCount; index += 1) {
    const regionIndex = Math.floor(random() * regionCount);
    const region = CORTEX_REGIONS[regionIndex];
    const color = regionColorObjects[regionIndex];
    const spread = region.spread * 1.5;
    gliaPositions[index * 3] = region.anchor[0] + gaussian(random) * spread;
    gliaPositions[index * 3 + 1] =
      region.anchor[1] + gaussian(random) * spread * 0.85;
    gliaPositions[index * 3 + 2] = region.anchor[2] + gaussian(random) * spread;
    const tint = 0.5 + random() * 0.4;
    gliaColors[index * 3] = color.r * tint;
    gliaColors[index * 3 + 1] = color.g * tint;
    gliaColors[index * 3 + 2] = color.b * tint;
    gliaRank[index] = 0;
    gliaSeed[index] = random();
    gliaBright[index] = 0.1 + random() * 0.14;
  }
  const gliaGeometry = new THREE.BufferGeometry();
  gliaGeometry.setAttribute("position", new THREE.BufferAttribute(gliaPositions, 3));
  gliaGeometry.setAttribute("aColor", new THREE.BufferAttribute(gliaColors, 3));
  gliaGeometry.setAttribute("aRank", new THREE.BufferAttribute(gliaRank, 1));
  gliaGeometry.setAttribute("aSeed", new THREE.BufferAttribute(gliaSeed, 1));
  gliaGeometry.setAttribute("aActive", new THREE.BufferAttribute(gliaActive, 1));
  gliaGeometry.setAttribute("aBright", new THREE.BufferAttribute(gliaBright, 1));
  const gliaMaterial = new THREE.ShaderMaterial({
    uniforms: {
      uTime: { value: 0 },
      uSize: { value: 0.012 },
      uScale: { value: pointScale() },
    },
    vertexShader: NEURON_VERTEX_SHADER,
    fragmentShader: NEURON_FRAGMENT_SHADER,
    transparent: true,
    depthWrite: false,
    blending: THREE.AdditiveBlending,
  });
  cortex.add(new THREE.Points(gliaGeometry, gliaMaterial));

  // ═══════════════════════════════════════════════
  // SYNAPSES — short local wiring inside each region
  // ═══════════════════════════════════════════════
  const synapsesPerRegion = 260;
  const synapseSegments = regionCount * synapsesPerRegion;
  const synapsePositions = new Float32Array(synapseSegments * 6);
  const synapseColors = new Float32Array(synapseSegments * 6);
  const synapseSeeds = new Float32Array(synapseSegments * 2);
  const synapseBright = new Float32Array(synapseSegments * 2);
  /** Buffer slots owned by each region, so activity can address them. */
  const synapseRegionSlots: Array<{ start: number; end: number }> = [];

  let segment = 0;
  for (let regionIndex = 0; regionIndex < regionCount; regionIndex += 1) {
    const indices = regionPointIndices[regionIndex];
    const color = regionColorObjects[regionIndex];
    const start = segment * 2;
    for (let s = 0; s < synapsesPerRegion; s += 1) {
      const a = indices[Math.floor(random() * indices.length)];
      // Wiring is strictly local: sample a pool of partners, keep the closest,
      // and collapse the segment when even that one is a long hop. Without the
      // cut-off the mass reads as a scribble instead of dendritic tissue.
      let b = a;
      let bestDistance = Infinity;
      for (let attempt = 0; attempt < 14; attempt += 1) {
        const candidate = indices[Math.floor(random() * indices.length)];
        if (candidate === a) continue;
        const dx = neuronPositions[candidate * 3] - neuronPositions[a * 3];
        const dy = neuronPositions[candidate * 3 + 1] - neuronPositions[a * 3 + 1];
        const dz = neuronPositions[candidate * 3 + 2] - neuronPositions[a * 3 + 2];
        const distance = dx * dx + dy * dy + dz * dz;
        if (distance < bestDistance) {
          bestDistance = distance;
          b = candidate;
        }
      }
      if (bestDistance > MAX_SYNAPSE_LENGTH * MAX_SYNAPSE_LENGTH) b = a;
      const base = segment * 6;
      synapsePositions[base] = neuronPositions[a * 3];
      synapsePositions[base + 1] = neuronPositions[a * 3 + 1];
      synapsePositions[base + 2] = neuronPositions[a * 3 + 2];
      synapsePositions[base + 3] = neuronPositions[b * 3];
      synapsePositions[base + 4] = neuronPositions[b * 3 + 1];
      synapsePositions[base + 5] = neuronPositions[b * 3 + 2];
      const tint = 0.6 + random() * 0.5;
      for (let vertex = 0; vertex < 2; vertex += 1) {
        synapseColors[base + vertex * 3] = color.r * tint;
        synapseColors[base + vertex * 3 + 1] = color.g * tint;
        synapseColors[base + vertex * 3 + 2] = color.b * tint;
        synapseSeeds[segment * 2 + vertex] = random();
        synapseBright[segment * 2 + vertex] = 0.4;
      }
      segment += 1;
    }
    synapseRegionSlots.push({ start, end: segment * 2 });
  }

  const synapseGeometry = new THREE.BufferGeometry();
  synapseGeometry.setAttribute(
    "position",
    new THREE.BufferAttribute(synapsePositions, 3),
  );
  synapseGeometry.setAttribute(
    "aColor",
    new THREE.BufferAttribute(synapseColors, 3),
  );
  synapseGeometry.setAttribute("aSeed", new THREE.BufferAttribute(synapseSeeds, 1));
  const synapseBrightAttribute = new THREE.BufferAttribute(synapseBright, 1);
  synapseGeometry.setAttribute("aBright", synapseBrightAttribute);

  const synapseMaterial = new THREE.ShaderMaterial({
    uniforms: { uTime: { value: 0 }, uOpacity: { value: 0.68 } },
    vertexShader: WIRE_VERTEX_SHADER,
    fragmentShader: WIRE_FRAGMENT_SHADER,
    transparent: true,
    depthWrite: false,
    blending: THREE.AdditiveBlending,
  });
  const synapses = new THREE.LineSegments(synapseGeometry, synapseMaterial);
  cortex.add(synapses);

  // ═══════════════════════════════════════════════
  // AXONS — long projections between subsystems
  // ═══════════════════════════════════════════════
  const axonSteps = 26;
  const axonCurves: THREE.QuadraticBezierCurve3[] = [];
  const axonVertexCount = CORTEX_AXONS.length * axonSteps;
  const axonPositions = new Float32Array(axonVertexCount * 3);
  const axonColors = new Float32Array(axonVertexCount * 3);
  const axonSeeds = new Float32Array(axonVertexCount);
  const axonBright = new Float32Array(axonVertexCount);
  const axonIndices: number[] = [];

  CORTEX_AXONS.forEach(([fromId, toId], axonIndex) => {
    const from = CORTEX_REGIONS.findIndex((region) => region.id === fromId);
    const to = CORTEX_REGIONS.findIndex((region) => region.id === toId);
    const a = new THREE.Vector3(...CORTEX_REGIONS[from].anchor);
    const b = new THREE.Vector3(...CORTEX_REGIONS[to].anchor);
    // Bow the bundle away from the centre so it arcs over the mass.
    const middle = a.clone().add(b).multiplyScalar(0.5);
    const bow = middle.clone().normalize().multiplyScalar(0.34 + random() * 0.26);
    const curve = new THREE.QuadraticBezierCurve3(a, middle.clone().add(bow), b);
    axonCurves.push(curve);
    const colorA = regionColorObjects[from];
    const colorB = regionColorObjects[to];
    const seed = random();
    for (let step = 0; step < axonSteps; step += 1) {
      const t = step / (axonSteps - 1);
      const point = curve.getPoint(t);
      const vertex = axonIndex * axonSteps + step;
      axonPositions[vertex * 3] = point.x;
      axonPositions[vertex * 3 + 1] = point.y;
      axonPositions[vertex * 3 + 2] = point.z;
      axonColors[vertex * 3] = colorA.r + (colorB.r - colorA.r) * t;
      axonColors[vertex * 3 + 1] = colorA.g + (colorB.g - colorA.g) * t;
      axonColors[vertex * 3 + 2] = colorA.b + (colorB.b - colorA.b) * t;
      axonSeeds[vertex] = seed;
      axonBright[vertex] = 0.3;
      if (step < axonSteps - 1) axonIndices.push(vertex, vertex + 1);
    }
  });

  const axonGeometry = new THREE.BufferGeometry();
  axonGeometry.setAttribute("position", new THREE.BufferAttribute(axonPositions, 3));
  axonGeometry.setAttribute("aColor", new THREE.BufferAttribute(axonColors, 3));
  axonGeometry.setAttribute("aSeed", new THREE.BufferAttribute(axonSeeds, 1));
  const axonBrightAttribute = new THREE.BufferAttribute(axonBright, 1);
  axonGeometry.setAttribute("aBright", axonBrightAttribute);
  axonGeometry.setIndex(axonIndices);

  const axonMaterial = new THREE.ShaderMaterial({
    uniforms: { uTime: { value: 0 }, uOpacity: { value: 0.42 } },
    vertexShader: WIRE_VERTEX_SHADER,
    fragmentShader: WIRE_FRAGMENT_SHADER,
    transparent: true,
    depthWrite: false,
    blending: THREE.AdditiveBlending,
  });
  const axons = new THREE.LineSegments(axonGeometry, axonMaterial);
  cortex.add(axons);

  // ═══════════════════════════════════════════════
  // SPIKES — traffic travelling the axon bundles
  // ═══════════════════════════════════════════════
  const spikeCount = 168;
  const spikePositions = new Float32Array(spikeCount * 3);
  const spikeColors = new Float32Array(spikeCount * 3);
  const spikeSeed = new Float32Array(spikeCount);
  const spikeRank = new Float32Array(spikeCount);
  const spikeActive = new Float32Array(spikeCount);
  const spikeBright = new Float32Array(spikeCount);
  interface SpikeTrack {
    axon: number;
    speed: number;
    phase: number;
    region: number;
  }
  const spikeTracks: SpikeTrack[] = [];
  for (let index = 0; index < spikeCount; index += 1) {
    const axon = Math.floor(random() * CORTEX_AXONS.length);
    const fromId = CORTEX_AXONS[axon][0];
    const region = CORTEX_REGIONS.findIndex((entry) => entry.id === fromId);
    spikeTracks.push({
      axon,
      speed: 0.14 + random() * 0.36,
      phase: random(),
      region,
    });
    const color = regionColorObjects[region];
    spikeColors[index * 3] = Math.min(1, color.r * 0.55 + 0.55);
    spikeColors[index * 3 + 1] = Math.min(1, color.g * 0.55 + 0.55);
    spikeColors[index * 3 + 2] = Math.min(1, color.b * 0.55 + 0.6);
    spikeSeed[index] = random();
    spikeRank[index] = index / spikeCount;
    spikeActive[index] = 0.4;
    spikeBright[index] = 0.8;
  }
  const spikeGeometry = new THREE.BufferGeometry();
  const spikePositionAttribute = new THREE.BufferAttribute(spikePositions, 3);
  spikePositionAttribute.setUsage(THREE.DynamicDrawUsage);
  spikeGeometry.setAttribute("position", spikePositionAttribute);
  spikeGeometry.setAttribute("aColor", new THREE.BufferAttribute(spikeColors, 3));
  spikeGeometry.setAttribute("aSeed", new THREE.BufferAttribute(spikeSeed, 1));
  spikeGeometry.setAttribute("aRank", new THREE.BufferAttribute(spikeRank, 1));
  const spikeActiveAttribute = new THREE.BufferAttribute(spikeActive, 1);
  spikeGeometry.setAttribute("aActive", spikeActiveAttribute);
  spikeGeometry.setAttribute("aBright", new THREE.BufferAttribute(spikeBright, 1));
  const spikeMaterial = new THREE.ShaderMaterial({
    uniforms: {
      uTime: { value: 0 },
      uSize: { value: 0.036 },
      uScale: { value: pointScale() },
    },
    vertexShader: NEURON_VERTEX_SHADER,
    fragmentShader: NEURON_FRAGMENT_SHADER,
    transparent: true,
    depthWrite: false,
    blending: THREE.AdditiveBlending,
  });
  const spikes = new THREE.Points(spikeGeometry, spikeMaterial);
  cortex.add(spikes);

  // ═══════════════════════════════════════════════
  // FILAMENTS — the discharge streaking past the mass
  // ═══════════════════════════════════════════════
  const filamentCount = 148;
  const filamentSteps = 12;
  const filamentVertices = filamentCount * filamentSteps;
  const filamentPositions = new Float32Array(filamentVertices * 3);
  const filamentColors = new Float32Array(filamentVertices * 3);
  const filamentT = new Float32Array(filamentVertices);
  const filamentSeed = new Float32Array(filamentVertices);
  const filamentIndices: number[] = [];
  // The discharge streaks. These were near-white (0xf0f0f0) because the grade
  // pass inverted the frame: on paper they landed as fine dark ink. Rendered
  // straight on black at that value they are blown-out white bars that own
  // the picture, so the base tone drops to about a third the level — the
  // streaks read as light coming off the mass rather than as scratches over
  // it. THE LEVEL is the tuned part and is unchanged at 0x4a.
  //
  // The hue was not tuned, it was inherited, and it had gone stale: this was
  // 0x3a2a5c under the amethyst accent, then 0x4a1216 under the Audi scarlet
  // — where it STAYED through the whole azure pass, because the local name is
  // `white` and a grep for the retired red never looks in a variable called
  // that. It is greyscale now (2026-08-10) along with the rest of the scene,
  // so there is no hue left here to go stale.
  const white = new THREE.Color(0x4a4a4a);

  for (let filament = 0; filament < filamentCount; filament += 1) {
    const theta = random() * Math.PI * 2;
    const phi = Math.acos(2 * random() - 1);
    const direction = new THREE.Vector3(
      Math.sin(phi) * Math.cos(theta),
      Math.cos(phi) * 0.72,
      Math.sin(phi) * Math.sin(theta),
    ).normalize();
    // A perpendicular drift gives each streak a slight curve.
    const drift = new THREE.Vector3(gaussian(random), gaussian(random), gaussian(random))
      .cross(direction)
      .normalize()
      .multiplyScalar(0.24 + random() * 0.5);
    const inner = 0.35 + random() * 1.15;
    const outer = inner + 2.4 + random() * 4.2;
    const seed = random();
    const tone = random() > 0.72
      ? regionColorObjects[Math.floor(random() * regionCount)]
      : white;
    for (let step = 0; step < filamentSteps; step += 1) {
      const t = step / (filamentSteps - 1);
      const radius = inner + (outer - inner) * t;
      const vertex = filament * filamentSteps + step;
      filamentPositions[vertex * 3] =
        direction.x * radius + drift.x * t * t * radius * 0.34;
      filamentPositions[vertex * 3 + 1] =
        direction.y * radius + drift.y * t * t * radius * 0.34;
      filamentPositions[vertex * 3 + 2] =
        direction.z * radius + drift.z * t * t * radius * 0.34;
      // Fades OUT along its length now (1 -> 0.34 rather than 0.72 -> 1):
      // a streak is brightest where it leaves the mass and dies as it travels,
      // which is what stops 148 of them from meeting in one solid white star.
      const blend = 1 - t * 0.66;
      filamentColors[vertex * 3] = Math.min(1.4, (white.r * 0.7 + tone.r * 0.4) * blend);
      filamentColors[vertex * 3 + 1] = Math.min(1.4, (white.g * 0.7 + tone.g * 0.4) * blend);
      filamentColors[vertex * 3 + 2] = Math.min(1.4, (white.b * 0.7 + tone.b * 0.4) * blend);
      filamentT[vertex] = t;
      filamentSeed[vertex] = seed;
      if (step < filamentSteps - 1) filamentIndices.push(vertex, vertex + 1);
    }
  }

  const filamentGeometry = new THREE.BufferGeometry();
  filamentGeometry.setAttribute(
    "position",
    new THREE.BufferAttribute(filamentPositions, 3),
  );
  filamentGeometry.setAttribute(
    "aColor",
    new THREE.BufferAttribute(filamentColors, 3),
  );
  filamentGeometry.setAttribute("aT", new THREE.BufferAttribute(filamentT, 1));
  filamentGeometry.setAttribute("aSeed", new THREE.BufferAttribute(filamentSeed, 1));
  filamentGeometry.setIndex(filamentIndices);
  const filamentMaterial = new THREE.ShaderMaterial({
    uniforms: { uTime: { value: 0 }, uEnergy: { value: 0.42 } },
    vertexShader: FILAMENT_VERTEX_SHADER,
    fragmentShader: WIRE_FRAGMENT_SHADER,
    transparent: true,
    depthWrite: false,
    blending: THREE.AdditiveBlending,
  });
  const filaments = new THREE.LineSegments(filamentGeometry, filamentMaterial);
  cortex.add(filaments);

  // ═══════════════════════════════════════════════
  // CORE — the hot centre everything projects through
  // ═══════════════════════════════════════════════
  const coreCanvas = document.createElement("canvas");
  coreCanvas.width = coreCanvas.height = 128;
  const coreContext = coreCanvas.getContext("2d")!;
  const coreGradient = coreContext.createRadialGradient(64, 64, 0, 64, 64, 64);
  // Greyscale with the rest of the scene (2026-08-10). The two middle stops
  // were a cold azure falloff; they are now the same two LEVELS with the hue
  // taken out, so the core's shape and reach are untouched.
  coreGradient.addColorStop(0, "rgba(255,255,255,0.9)");
  coreGradient.addColorStop(0.14, "rgba(228,228,228,0.34)");
  coreGradient.addColorStop(0.4, "rgba(160,160,160,0.08)");
  coreGradient.addColorStop(1, "rgba(0,0,0,0)");
  coreContext.fillStyle = coreGradient;
  coreContext.fillRect(0, 0, 128, 128);
  const coreTexture = new THREE.CanvasTexture(coreCanvas);
  const coreMaterial = new THREE.SpriteMaterial({
    map: coreTexture,
    transparent: true,
    depthWrite: false,
    blending: THREE.AdditiveBlending,
    opacity: 0.7,
  });
  const core = new THREE.Sprite(coreMaterial);
  core.scale.set(0.62, 0.62, 1);
  cortex.add(core);

  // ═══════════════════════════════════════════════
  // FIELD — distant motes so the cortex sits in space
  // ═══════════════════════════════════════════════
  const moteCount = 900;
  const motePositions = new Float32Array(moteCount * 3);
  const moteColors = new Float32Array(moteCount * 3);
  const moteRank = new Float32Array(moteCount);
  const moteSeed = new Float32Array(moteCount);
  const moteActive = new Float32Array(moteCount);
  const moteBright = new Float32Array(moteCount);
  for (let index = 0; index < moteCount; index += 1) {
    const radius = 5 + Math.pow(random(), 0.5) * 22;
    const theta = random() * Math.PI * 2;
    const phi = Math.acos(2 * random() - 1);
    motePositions[index * 3] = radius * Math.sin(phi) * Math.cos(theta);
    motePositions[index * 3 + 1] = radius * Math.cos(phi);
    motePositions[index * 3 + 2] = radius * Math.sin(phi) * Math.sin(theta);
    // Two mote populations survive the monochrome pass as two brightnesses
    // (luminance-matched to the old blue/warm pair).
    const bright = random() > 0.86;
    const tone = bright ? 0.77 : 0.58;
    moteColors[index * 3] = tone;
    moteColors[index * 3 + 1] = tone;
    moteColors[index * 3 + 2] = tone;
    moteRank[index] = 0;
    moteSeed[index] = random();
    moteActive[index] = 1;
    moteBright[index] = 0.16 + random() * 0.24;
  }
  const moteGeometry = new THREE.BufferGeometry();
  moteGeometry.setAttribute("position", new THREE.BufferAttribute(motePositions, 3));
  moteGeometry.setAttribute("aColor", new THREE.BufferAttribute(moteColors, 3));
  moteGeometry.setAttribute("aRank", new THREE.BufferAttribute(moteRank, 1));
  moteGeometry.setAttribute("aSeed", new THREE.BufferAttribute(moteSeed, 1));
  moteGeometry.setAttribute("aActive", new THREE.BufferAttribute(moteActive, 1));
  moteGeometry.setAttribute("aBright", new THREE.BufferAttribute(moteBright, 1));
  const moteMaterial = new THREE.ShaderMaterial({
    uniforms: {
      uTime: { value: 0 },
      uSize: { value: 0.045 },
      uScale: { value: pointScale() },
    },
    vertexShader: NEURON_VERTEX_SHADER,
    fragmentShader: NEURON_FRAGMENT_SHADER,
    transparent: true,
    depthWrite: false,
    blending: THREE.AdditiveBlending,
  });
  const motes = new THREE.Points(moteGeometry, moteMaterial);
  scene.add(motes);

  // ═══════════════════════════════════════════════
  // CAMERA CONTROL
  // ═══════════════════════════════════════════════
  const sphericalScratch = new THREE.Spherical();
  const offsetScratch = new THREE.Vector3();
  const projectionScratch = new THREE.Vector3();
  const anchorScratch = new THREE.Vector3();
  const toCameraScratch = new THREE.Vector3();
  const spikePointScratch = new THREE.Vector3();
  let lastDirectInteractionAt = performance.now();

  function rotateBy(deltaTheta: number, deltaPhi: number) {
    lastDirectInteractionAt = performance.now();
    offsetScratch.copy(camera.position).sub(controls.target);
    sphericalScratch.setFromVector3(offsetScratch);
    sphericalScratch.theta -= deltaTheta;
    sphericalScratch.phi = THREE.MathUtils.clamp(
      sphericalScratch.phi - deltaPhi,
      0.05,
      Math.PI - 0.05,
    );
    sphericalScratch.makeSafe();
    offsetScratch.setFromSpherical(sphericalScratch);
    camera.position.copy(controls.target).add(offsetScratch);
    camera.lookAt(controls.target);
  }

  function zoomBy(factor: number) {
    lastDirectInteractionAt = performance.now();
    offsetScratch.copy(camera.position).sub(controls.target);
    const distance = THREE.MathUtils.clamp(
      offsetScratch.length() * factor,
      MIN_DISTANCE,
      MAX_DISTANCE,
    );
    offsetScratch.setLength(distance);
    camera.position.copy(controls.target).add(offsetScratch);
  }

  function resetView() {
    lastDirectInteractionAt = performance.now();
    camera.position.copy(HOME_POSITION);
    controls.target.set(0, 0, 0);
    camera.lookAt(controls.target);
    controls.update();
  }

  // ═══════════════════════════════════════════════
  // LIVE READINGS
  // ═══════════════════════════════════════════════
  const regionLoad = new Float32Array(regionCount).fill(0.34);
  const regionLoadTarget = new Float32Array(regionCount).fill(0.34);
  const regionFill = new Float32Array(regionCount);
  const regionFillTarget = new Float32Array(regionCount);
  const regionAttention = new Float32Array(regionCount);
  CORTEX_REGIONS.forEach((region, index) => {
    regionFill[index] = region.baseNeurons / region.capacity;
    regionFillTarget[index] = regionFill[index];
  });

  let readingsDirty = true;

  function setRegionSamples(samples: readonly CortexRegionSample[]) {
    for (const sample of samples) {
      const index = CORTEX_REGIONS.findIndex((region) => region.id === sample.id);
      if (index < 0) continue;
      const region = CORTEX_REGIONS[index];
      regionFillTarget[index] = THREE.MathUtils.clamp(
        sample.neurons / region.capacity,
        0,
        1,
      );
      regionLoadTarget[index] = THREE.MathUtils.clamp(sample.load, 0, 1);
      regionAttention[index] = sample.attention ? 1 : 0;
    }
    readingsDirty = true;
  }

  /** Pushes the eased region readings into every geometry that shows them. */
  function publishRegionReadings(blend: number, globalEnergy: number) {
    let dirty = readingsDirty;
    readingsDirty = false;
    for (let index = 0; index < regionCount; index += 1) {
      const nextFill = regionFill[index]
        + (regionFillTarget[index] - regionFill[index]) * blend;
      const nextLoad = regionLoad[index]
        + (regionLoadTarget[index] - regionLoad[index]) * blend;
      if (
        Math.abs(nextFill - regionFill[index]) > 0.0006
        || Math.abs(nextLoad - regionLoad[index]) > 0.0006
      ) {
        dirty = true;
      }
      regionFill[index] = nextFill;
      regionLoad[index] = nextLoad;
    }
    if (!dirty) return;
    for (let index = 0; index < regionCount; index += 1) {
      const offset = regionOffsets[index];
      const region = CORTEX_REGIONS[index];
      const fill = regionFill[index];
      // A subsystem needing attention burns hotter than its load alone implies,
      // so a degraded region is visible in the mass before you read its chip.
      const brightness = THREE.MathUtils.clamp(
        0.34
          + regionLoad[index] * 0.78
          + globalEnergy * 0.18
          + regionAttention[index] * 0.45,
        0,
        1.8,
      );
      for (let n = 0; n < region.capacity; n += 1) {
        neuronActive[offset + n] = fill;
        neuronBright[offset + n] = brightness;
      }
      const slot = synapseRegionSlots[index];
      for (let vertex = slot.start; vertex < slot.end; vertex += 1) {
        synapseBright[vertex] = brightness * 0.72;
      }
    }
    CORTEX_AXONS.forEach(([fromId, toId], axonIndex) => {
      const from = CORTEX_REGIONS.findIndex((region) => region.id === fromId);
      const to = CORTEX_REGIONS.findIndex((region) => region.id === toId);
      const traffic = (regionLoad[from] + regionLoad[to]) * 0.5;
      for (let step = 0; step < axonSteps; step += 1) {
        axonBright[axonIndex * axonSteps + step] = 0.2 + traffic * 1.05;
      }
    });
    for (let index = 0; index < spikeCount; index += 1) {
      spikeActive[index] = THREE.MathUtils.clamp(
        0.12 + regionLoad[spikeTracks[index].region] * 1.1,
        0,
        1,
      );
    }
    neuronActiveAttribute.needsUpdate = true;
    neuronBrightAttribute.needsUpdate = true;
    synapseBrightAttribute.needsUpdate = true;
    axonBrightAttribute.needsUpdate = true;
    spikeActiveAttribute.needsUpdate = true;
  }

  // ═══════════════════════════════════════════════
  // ANIMATION
  // ═══════════════════════════════════════════════
  let rafId = 0;
  let disposed = false;
  let lastAnimationFrameTime = 0;
  let frameBudgetMs = 0;
  let animationTime = 0;
  let visualState: EeveeVisualState = "idle";
  let audioLevel = 0;
  let audioLevelAt = 0;
  let talkLevel = 0;
  let lastProjectionAt = 0;
  let projectionListener: ((projections: CortexRegionProjection[]) => void) | null =
    null;
  const reducedMotionQuery = window.matchMedia("(prefers-reduced-motion: reduce)");
  let reducedMotion = reducedMotionQuery.matches;

  function setAudioLevel(level: number) {
    if (!Number.isFinite(level)) return;
    audioLevel = THREE.MathUtils.clamp(level, 0, 1);
    audioLevelAt = performance.now();
  }

  const onReducedMotion = (event: MediaQueryListEvent) => {
    reducedMotion = event.matches;
  };
  reducedMotionQuery.addEventListener("change", onReducedMotion);

  function setVisualState(state: EeveeVisualState) {
    visualState = state;
  }

  function onProjections(
    listener: (projections: CortexRegionProjection[]) => void,
  ): () => void {
    projectionListener = listener;
    return () => {
      if (projectionListener === listener) projectionListener = null;
    };
  }

  function emitProjections(frameTime: number) {
    if (!projectionListener) return;
    if (frameTime - lastProjectionAt < PROJECTION_INTERVAL_MS) return;
    lastProjectionAt = frameTime;
    const surface = renderer.domElement;
    const halfWidth = surface.clientWidth / 2;
    const halfHeight = surface.clientHeight / 2;
    const projections = CORTEX_REGIONS.map((region) => {
      anchorScratch.set(...region.anchor);
      cortex.localToWorld(anchorScratch);
      const worldDepth = anchorScratch.distanceTo(camera.position);
      // How much the region faces the camera, so buried chips can recede.
      toCameraScratch.copy(anchorScratch).sub(camera.position).normalize();
      projectionScratch.copy(anchorScratch).normalize();
      const facing = THREE.MathUtils.clamp(
        0.5 - projectionScratch.dot(toCameraScratch) * 0.85,
        0.14,
        1,
      );
      // Chips are anchored outside the mass along the same radial they belong
      // to, so twelve labels splay apart instead of stacking over the core.
      projectionScratch
        .set(...region.anchor)
        .multiplyScalar(LABEL_STANDOFF)
        .applyMatrix4(cortex.matrixWorld)
        .project(camera);
      return {
        id: region.id,
        x: (projectionScratch.x + 1) * halfWidth,
        y: (1 - projectionScratch.y) * halfHeight,
        facing,
        depth: worldDepth,
      } satisfies CortexRegionProjection;
    });
    projectionListener(projections);
  }

  function animate(frameTime = performance.now()) {
    if (disposed) return;
    rafId = requestAnimationFrame(animate);
    if (document.hidden) {
      lastAnimationFrameTime = frameTime;
      frameBudgetMs = 0;
      return;
    }
    const targetFrameRate = targetFrameRateForState(visualState, reducedMotion);
    const deltaMs =
      lastAnimationFrameTime === 0
        ? 1000 / targetFrameRate
        : frameTime - lastAnimationFrameTime;
    lastAnimationFrameTime = frameTime;
    const frameDecision = advanceFrameBudget(
      frameBudgetMs,
      deltaMs,
      targetFrameRate,
    );
    frameBudgetMs = frameDecision.remainingBudgetMs;
    if (!frameDecision.render) return;

    const elapsed = frameDecision.elapsedMs;
    if (!reducedMotion) animationTime += elapsed / 1000;
    const time = animationTime;
    const profile = STATE_VISUAL_PROFILES[visualState];
    const kinetics = sampleCoreKinetics(visualState, animationTime, reducedMotion);
    const energy = profile.energy;
    const frameScale = Math.min(3, elapsed / (1000 / 60));
    const audioFresh = performance.now() - audioLevelAt <= 400 ? audioLevel : 0;
    const talkTarget = audioFresh * (reducedMotion ? 0.2 : 1);
    const talkBlend = 1 - Math.exp(-elapsed / (talkTarget > talkLevel ? 55 : 180));
    talkLevel += (talkTarget - talkLevel) * talkBlend;

    publishRegionReadings(1 - Math.exp(-elapsed / 420), energy * 0.4 + talkLevel);

    // The mass holds still under the owner's hand and drifts when left alone.
    const untouchedFor = frameTime - lastDirectInteractionAt;
    const precession = untouchedFor > 3600 && !reducedMotion
      ? 0.5 + (profile.autoRotate ? profile.autoSpeed * 0.35 : 0)
      : 0;
    cortex.rotation.y += 0.00042 * precession * frameScale;
    cortex.rotation.x = Math.sin(time * 0.06) * 0.03 * precession;

    // Held approval compresses the mass; blocked and failed states fracture it.
    const breath = CORTEX_SCALE * (1 + talkLevel * 0.012);
    cortex.scale.set(
      kinetics.shellScale.x * breath,
      kinetics.shellScale.y * breath,
      kinetics.shellScale.z * breath,
    );

    neuronMaterial.uniforms.uTime.value = time;
    gliaMaterial.uniforms.uTime.value = time * 0.5;
    synapseMaterial.uniforms.uTime.value = time;
    axonMaterial.uniforms.uTime.value = time;
    spikeMaterial.uniforms.uTime.value = time;
    moteMaterial.uniforms.uTime.value = time * 0.35;
    filamentMaterial.uniforms.uTime.value = time;

    synapseMaterial.uniforms.uOpacity.value = 0.42 + profile.coherence * 0.4;
    axonMaterial.uniforms.uOpacity.value =
      0.26 + kinetics.connectionActivity * 0.5;
    filamentMaterial.uniforms.uEnergy.value = THREE.MathUtils.clamp(
      0.3 + energy * 0.3 + talkLevel * 0.4 + kinetics.pulse * 0.1,
      0.16,
      1.0,
    );

    // Spikes ride the bundles at a rate set by the state's connection activity.
    const spikeSpeed = 0.2 + kinetics.connectionActivity * 0.9;
    for (let index = 0; index < spikeCount; index += 1) {
      const track = spikeTracks[index];
      const t = (track.phase + time * track.speed * spikeSpeed) % 1;
      axonCurves[track.axon].getPoint(t, spikePointScratch);
      spikePositions[index * 3] = spikePointScratch.x;
      spikePositions[index * 3 + 1] = spikePointScratch.y;
      spikePositions[index * 3 + 2] = spikePointScratch.z;
    }
    spikePositionAttribute.needsUpdate = true;

    const corePulse = 0.58 + kinetics.pulse * 0.16 * energy + talkLevel * 0.4;
    core.scale.set(corePulse, corePulse, 1);
    coreMaterial.opacity = THREE.MathUtils.clamp(
      0.16 + kinetics.pulse * 0.14 * energy + talkLevel * 0.3,
      0.06,
      0.6,
    );

    // Halve the whole expression BEFORE clamping. Simply tightening the clamp
    // to [0.16, 0.58] would have been wrong: every busy state (thinking,
    // dispatching, speaking, assisting, warning) already evaluated above 0.58,
    // so they would all have pinned to the ceiling and become indistinguishable
    // — the bloom would stop reporting state at all. Scaling first keeps the
    // per-state spread intact and just moves the whole ladder down.
    bloom.strength = THREE.MathUtils.clamp(
      ((0.46 + kinetics.pulse * 0.14) * (0.72 + energy * 0.34) * profile.bloom
        + talkLevel * 0.18) * 0.5,
      0.16,
      0.58,
    );
    renderer.toneMappingExposure = 1.0 + energy * 0.12;
    // The dissolve's inner edge: the radius (in the grade pass's centred,
    // aspect-corrected space, where the frame's short axis reaches 0.5) at
    // which the lattice starts eating the frame. `profile.distortion` used to
    // scale the chromatic offset; that offset is deleted, so rather than leave
    // an orphaned field behind it is rebound here — it is an owner-tuned
    // per-state ramp meaning "how far from composed this state is", and that
    // reads just as well as an encroaching lattice as it did as a lens error.
    // Higher distortion pulls the edge inward, so `error` (1.34) frays close to
    // the core while `sleeping` (0.12) barely loses its corners.
    gradePass.uniforms.uDissolve.value = THREE.MathUtils.clamp(
      0.64 - profile.distortion * 0.18 - energy * 0.06,
      0.24,
      0.64,
    );

    motes.rotation.y += 0.00006 * frameScale;

    controls.update();
    composer.render();
    emitProjections(frameTime);
  }

  function onVisibilityChange() {
    // Never treat time spent suspended in the background as animation work
    // that must be replayed when Eevee becomes visible again.
    lastAnimationFrameTime = performance.now();
    frameBudgetMs = 0;
    lastProjectionAt = 0;
  }
  document.addEventListener("visibilitychange", onVisibilityChange);
  animate();

  function onResize() {
    const nextWidth = container.clientWidth;
    const nextHeight = container.clientHeight;
    if (nextWidth === 0 || nextHeight === 0) return;
    camera.aspect = nextWidth / nextHeight;
    camera.updateProjectionMatrix();
    renderer.setSize(nextWidth, nextHeight);
    composer.setSize(nextWidth, nextHeight);
    // The grade pass never used to be touched here because nothing in it cared
    // about size. The hex dissolve does: without this the cells stay stretched
    // to whatever aspect the window had at mount, which is very visible the
    // first time the panel is resized.
    gradePass.uniforms.uResolution.value.set(nextWidth, nextHeight);
    const scale = pointScale();
    neuronMaterial.uniforms.uScale.value = scale;
    gliaMaterial.uniforms.uScale.value = scale;
    spikeMaterial.uniforms.uScale.value = scale;
    moteMaterial.uniforms.uScale.value = scale;
    lastProjectionAt = 0;
  }
  window.addEventListener("resize", onResize);
  const resizeObserver = new ResizeObserver(onResize);
  resizeObserver.observe(container);

  function dispose() {
    disposed = true;
    cancelAnimationFrame(rafId);
    projectionListener = null;
    window.removeEventListener("resize", onResize);
    document.removeEventListener("visibilitychange", onVisibilityChange);
    resizeObserver.disconnect();
    reducedMotionQuery.removeEventListener("change", onReducedMotion);
    controls.dispose();
    const disposedGeometries = new Set<THREE.BufferGeometry>();
    const disposedMaterials = new Set<THREE.Material>();
    const disposedTextures = new Set<THREE.Texture>();
    scene.traverse((object) => {
      const mesh = object as THREE.Mesh;
      if (mesh.geometry && !disposedGeometries.has(mesh.geometry)) {
        disposedGeometries.add(mesh.geometry);
        mesh.geometry.dispose();
      }
      const materials = Array.isArray(mesh.material) ? mesh.material : [mesh.material];
      for (const material of materials) {
        if (!material || disposedMaterials.has(material)) continue;
        disposedMaterials.add(material);
        const mapped = material as THREE.Material & { map?: THREE.Texture };
        if (mapped.map && !disposedTextures.has(mapped.map)) {
          disposedTextures.add(mapped.map);
          mapped.map.dispose();
        }
        material.dispose();
      }
    });
    bloom.dispose();
    gradePass.dispose();
    composer.dispose();
    renderer.dispose();
    renderer.forceContextLoss();
    renderer.domElement.remove();
  }

  return {
    rotateBy,
    zoomBy,
    zoomIn: () => zoomBy(0.7),
    zoomOut: () => zoomBy(1.45),
    resetView,
    setVisualState,
    setAudioLevel,
    setRegionSamples,
    onProjections,
    dispose,
  };
}
