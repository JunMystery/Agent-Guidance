// Reusable 3D perspective projection, camera controller, and shared canvas/graph helpers.

const GOLDEN_ANGLE = Math.PI * (3 - Math.sqrt(5));

export const ZOOM_BOUNDS = {
  '3d': { min: 0.35, max: 3.2 },
  '2d': { min: 0.15, max: 3.5 }
};

export function fibonacciSpherePoint(idx, total, radius) {
  if (total <= 1) return { x: 0, y: 0, z: 0 };
  const y = 1 - ((idx + 0.5) / total) * 2;
  const r = Math.sqrt(Math.max(0, 1 - y * y));
  const theta = GOLDEN_ANGLE * idx + 0.4;
  return {
    x: Math.cos(theta) * r * radius,
    y: y * radius * 0.88,
    z: Math.sin(theta) * r * radius
  };
}

export function setupCanvasDpr(canvas, ctx) {
  const dpr = Math.min(window.devicePixelRatio || 1, 2);
  const rect = canvas.getBoundingClientRect();
  const W = rect.width || 700;
  const H = rect.height || 540;
  canvas.width = Math.round(W * dpr);
  canvas.height = Math.round(H * dpr);
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  return { W, H, dpr };
}

export function buildAdjacencyMap(edgeList) {
  const adj = new Map();
  for (const e of edgeList) {
    if (!adj.has(e.source)) adj.set(e.source, new Set());
    if (!adj.has(e.target)) adj.set(e.target, new Set());
    adj.get(e.source).add(e.target);
    adj.get(e.target).add(e.source);
  }
  return adj;
}

export function clampZoom(mode, value) {
  const b = ZOOM_BOUNDS[mode === '2d' ? '2d' : '3d'];
  return Math.min(b.max, Math.max(b.min, value));
}

export function normalizeAngle(angle) {
  let a = angle;
  while (a > Math.PI) a -= Math.PI * 2;
  while (a < -Math.PI) a += Math.PI * 2;
  return a;
}

export function createCameraState(opts = {}) {
  const yaw = opts.yaw ?? -0.45;
  const pitch = opts.pitch ?? 0.28;
  const zoom = opts.zoom ?? 1.0;
  const panX = opts.panX ?? 0;
  const panY = opts.panY ?? 0;
  return {
    mode: opts.mode === '2d' ? '2d' : '3d',
    yaw,
    pitch,
    zoom,
    panX,
    panY,
    targetYaw: yaw,
    targetPitch: pitch,
    targetZoom: zoom,
    targetPanX: panX,
    targetPanY: panY,
    fov: opts.fov ?? 640,
    baseDistance: opts.baseDistance ?? 720,
    sceneRadius: opts.sceneRadius ?? 260
  };
}

export function projectPoint(x, y, z, cam, W, H) {
  if (cam.mode === '2d') {
    return {
      sx: W * 0.5 + cam.panX + x * cam.zoom,
      sy: H * 0.5 + cam.panY + y * cam.zoom,
      sz: 0,
      scale: cam.zoom,
      depthNorm: 1
    };
  }
  const cosY = Math.cos(cam.yaw);
  const sinY = Math.sin(cam.yaw);
  const x1 = x * cosY - z * sinY;
  const z1 = x * sinY + z * cosY;

  const cosP = Math.cos(cam.pitch);
  const sinP = Math.sin(cam.pitch);
  const y2 = y * cosP - z1 * sinP;
  const z2 = y * sinP + z1 * cosP;

  // Telephoto scaling keeps camera distance outside the scene sphere to avoid near-plane clipping.
  const scale = (cam.fov * Math.max(0.2, cam.zoom)) / Math.max(120, cam.baseDistance - z2);
  const depthNorm = Math.max(0, Math.min(1, (z2 / Math.max(120, cam.sceneRadius) + 1) * 0.5));
  return {
    sx: W * 0.5 + cam.panX + x1 * scale,
    sy: H * 0.5 + cam.panY + y2 * scale,
    sz: z2,
    scale,
    depthNorm
  };
}

export function projectSphere(x, y, z, radius, cam, W, H) {
  const p = projectPoint(x, y, z, cam, W, H);
  if (cam.mode === '2d' || radius <= 0) {
    return { ...p, screenR: Math.max(0, radius * p.scale) };
  }
  const d = Math.max(120, cam.baseDistance - p.sz);
  if (radius >= d * 0.85) {
    return { ...p, screenR: radius * p.scale };
  }
  const denom = d * d - radius * radius;
  const shift = (d * d) / denom;
  const optX = W * 0.5 + cam.panX;
  const optY = H * 0.5 + cam.panY;
  const dx = p.sx - optX;
  const dy = p.sy - optY;
  const rho = Math.hypot(dx, dy) / Math.max(1e-6, p.scale);
  const focal = cam.fov * Math.max(0.2, cam.zoom);
  return {
    ...p,
    sx: optX + dx * shift,
    sy: optY + dy * shift,
    screenR: (focal * radius * Math.sqrt(rho * rho + denom)) / denom
  };
}

function lerpScalar(curr, target, factor) {
  const diff = target - curr;
  return Math.abs(diff) < 1e-4 ? target : curr + diff * factor;
}

export function stepCamera(cam, lerp = 0.16) {
  const dy = normalizeAngle(cam.targetYaw - cam.yaw);
  cam.yaw = Math.abs(dy) < 1e-4 ? cam.targetYaw : cam.yaw + dy * lerp;
  cam.pitch = lerpScalar(cam.pitch, cam.targetPitch, lerp);
  cam.zoom = lerpScalar(cam.zoom, cam.targetZoom, lerp);
  cam.panX = lerpScalar(cam.panX, cam.targetPanX, lerp);
  cam.panY = lerpScalar(cam.panY, cam.targetPanY, lerp);
}

export function focusCameraOnPoint(cam, x, y, z, targetZoom) {
  if (cam.mode === '2d') {
    const z2d = clampZoom('2d', targetZoom ?? Math.max(cam.targetZoom, 1.05));
    cam.targetZoom = z2d;
    cam.targetPanX = -x * z2d;
    cam.targetPanY = -y * z2d;
    return;
  }
  const dist = Math.hypot(x, y, z);
  if (dist > 1e-4) {
    const rXz = Math.hypot(x, z);
    cam.targetYaw = Math.atan2(x, z);
    cam.targetPitch = Math.max(-1.25, Math.min(1.25, Math.atan2(y, rXz)));
  }
  cam.targetPanX = 0;
  cam.targetPanY = 0;
  cam.targetZoom = clampZoom('3d', targetZoom ?? Math.max(cam.targetZoom, 1.3));
}

function syncCameraTargets(cam) {
  cam.yaw = cam.targetYaw;
  cam.pitch = cam.targetPitch;
  cam.zoom = cam.targetZoom;
  cam.panX = cam.targetPanX;
  cam.panY = cam.targetPanY;
}

export function fitCameraToPoints(cam, points = [], W = 700, H = 540, immediate = false, fitFactor = 2.65) {
  if (cam.mode === '2d') {
    if (!points.length) return;
    let minX = Infinity, maxX = -Infinity, minY = Infinity, maxY = -Infinity;
    for (const p of points) {
      const r = p.radius || 12;
      minX = Math.min(minX, p.x - r);
      maxX = Math.max(maxX, p.x + r);
      minY = Math.min(minY, p.y - r);
      maxY = Math.max(maxY, p.y + r);
    }
    const gw = Math.max(maxX - minX, 120);
    const gh = Math.max(maxY - minY, 120);
    const pad = fitFactor < 2.0 ? 56 : 100;
    const scale = clampZoom('2d', Math.min((W - pad) / gw, (H - pad) / gh, 1.4));
    cam.targetZoom = scale;
    cam.targetPanX = -((minX + maxX) / 2) * scale;
    cam.targetPanY = -((minY + maxY) / 2) * scale;
    if (immediate) syncCameraTargets(cam);
    return;
  }

  let maxOriginR = 180;
  for (const p of points) {
    const d = Math.hypot(p.x || 0, p.y || 0, p.z || 0) + (p.radius || 14);
    if (Number.isFinite(d) && d > maxOriginR) maxOriginR = d;
  }
  cam.sceneRadius = Math.max(180, maxOriginR);
  const margin = fitFactor < 2.0 ? 52 : 80;
  const viewSpan = Math.max(240, Math.min(W, H) - margin);
  cam.baseDistance = Math.max(460, (cam.sceneRadius * fitFactor * cam.fov) / viewSpan);
  cam.targetZoom = 1.0;
  cam.targetPanX = 0;
  cam.targetPanY = 0;
  if (immediate) syncCameraTargets(cam);
}

export function hitTestProjected(sortedFrontToBack, mx, my, pad = 5) {
  for (let i = 0; i < sortedFrontToBack.length; i++) {
    const n = sortedFrontToBack[i];
    if (Math.hypot(n.sx - mx, n.sy - my) <= n.sRadius + pad) return n;
  }
  return null;
}

export function bindGraphCameraInteractions(canvas, cam, handlers) {
  let dragMode = null;
  let hasDragged = false;
  let suppressContext = false;
  let startX = 0, startY = 0, lastX = 0, lastY = 0;

  const localPos = (e) => {
    const cr = canvas.getBoundingClientRect();
    return { mx: e.clientX - cr.left, my: e.clientY - cr.top };
  };

  const onWheel = (e) => {
    e.preventDefault();
    const nextZoom = clampZoom(cam.mode, cam.targetZoom * (e.deltaY < 0 ? 1.12 : 0.89));
    if (cam.mode === '2d') {
      const { W, H } = handlers.getSize();
      const { mx, my } = localPos(e);
      const cx = mx - W * 0.5;
      const cy = my - H * 0.5;
      const ratio = nextZoom / Math.max(0.01, cam.targetZoom);
      cam.targetPanX = cx - (cx - cam.targetPanX) * ratio;
      cam.targetPanY = cy - (cy - cam.targetPanY) * ratio;
      cam.panX = cam.targetPanX;
      cam.panY = cam.targetPanY;
    }
    cam.targetZoom = nextZoom;
    cam.zoom = nextZoom;
    if (handlers.onZoom) handlers.onZoom(nextZoom);
  };

  const onMouseDown = (e) => {
    if (e.button !== 0 && e.button !== 2) return;
    dragMode = (e.button === 2 || e.shiftKey || cam.mode === '2d') ? 'pan' : 'rotate';
    hasDragged = false;
    suppressContext = false;
    startX = lastX = e.clientX;
    startY = lastY = e.clientY;
  };

  const onMouseMove = (e) => {
    if (dragMode) {
      const dx = e.clientX - lastX;
      const dy = e.clientY - lastY;
      if (Math.hypot(e.clientX - startX, e.clientY - startY) > 4) {
        hasDragged = true;
        if (dragMode === 'pan') suppressContext = true;
      }
      if (dragMode === 'rotate') {
        cam.targetYaw += dx * 0.0065;
        cam.yaw = cam.targetYaw;
        cam.targetPitch = Math.max(-1.35, Math.min(1.35, cam.targetPitch + dy * 0.0065));
        cam.pitch = cam.targetPitch;
      } else {
        cam.targetPanX += dx;
        cam.targetPanY += dy;
        cam.panX = cam.targetPanX;
        cam.panY = cam.targetPanY;
      }
      lastX = e.clientX;
      lastY = e.clientY;
      canvas.style.cursor = 'grabbing';
      return;
    }
    const { mx, my } = localPos(e);
    const found = handlers.hitTest(mx, my);
    if (handlers.onHover) handlers.onHover(found);
    canvas.style.cursor = found ? 'pointer' : 'grab';
  };

  const onMouseUp = () => { dragMode = null; };
  const onMouseLeave = () => { if (!dragMode && handlers.onHover) handlers.onHover(null); };
  const onContextMenu = (e) => { if (suppressContext) { e.preventDefault(); suppressContext = false; } };

  const onClick = (e) => {
    if (hasDragged) return;
    const { mx, my } = localPos(e);
    const clicked = handlers.hitTest(mx, my);
    if (clicked) handlers.onClickNode(clicked);
    else handlers.onClickEmpty();
  };

  const onDblClick = (e) => {
    const { mx, my } = localPos(e);
    if (!handlers.hitTest(mx, my)) handlers.onDblClickEmpty();
  };

  canvas.addEventListener('wheel', onWheel, { passive: false });
  canvas.addEventListener('mousedown', onMouseDown);
  canvas.addEventListener('mouseleave', onMouseLeave);
  canvas.addEventListener('click', onClick);
  canvas.addEventListener('dblclick', onDblClick);
  canvas.addEventListener('contextmenu', onContextMenu);
  window.addEventListener('mousemove', onMouseMove);
  window.addEventListener('mouseup', onMouseUp);

  return () => {
    canvas.removeEventListener('wheel', onWheel);
    canvas.removeEventListener('mousedown', onMouseDown);
    canvas.removeEventListener('mouseleave', onMouseLeave);
    canvas.removeEventListener('click', onClick);
    canvas.removeEventListener('dblclick', onDblClick);
    canvas.removeEventListener('contextmenu', onContextMenu);
    window.removeEventListener('mousemove', onMouseMove);
    window.removeEventListener('mouseup', onMouseUp);
  };
}
