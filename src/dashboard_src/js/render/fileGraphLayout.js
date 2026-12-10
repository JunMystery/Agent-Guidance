// Module-clustered 3D sphere and 2D island layout engine for File Dependency graphs.
import { fibonacciSpherePoint } from './graph3dEngine.js';

export const CLUSTER_PALETTE = [
  '#38bdf8', '#34d399', '#f59e0b', '#a78bfa', '#fb7185',
  '#22d3ee', '#fb923c', '#4ade80', '#e879f9', '#facc15'
];

const GOLDEN_ANGLE = Math.PI * (3 - Math.sqrt(5));

const CONTAINER_ROOTS = new Set([
  'src', 'lib', 'packages', 'apps', 'crates', 'internal', 'cmd', 'pkg', 'modules'
]);

export const calcFileNodeRadius = (loc = 0, syms = 0) =>
  Math.max(12, Math.min(34, Math.round((10 + Math.sqrt(Math.max(0, Number(loc) || 0)) * 0.65 + Math.log2(Math.max(0, Number(syms) || 0) + 1) * 2.0) * 10) / 10));

export function extractModuleCluster(filePath = '') {
  const clean = String(filePath || '').replace(/\\/g, '/').replace(/^\.?\/+/, '');
  if (!clean) return 'root';
  const parts = clean.split('/').filter(Boolean);
  if (parts.length >= 3 && CONTAINER_ROOTS.has(parts[0].toLowerCase())) {
    return `${parts[0]}/${parts[1]}`;
  }
  return parts.length >= 2 ? parts[0] : 'root';
}

// Plastic-constant R2 sequence constants decorrelate sphere direction from radial rank.
const R2_ALPHA_1 = 0.7548776662466927;
const R2_ALPHA_2 = 0.5698402909980532;

export function unitSphereDirection(idx, total) {
  if (total <= 1) return { x: 0, y: 0, z: 0 };
  const u = (0.5 + (idx + 1) * R2_ALPHA_1) % 1;
  const v = (0.5 + (idx + 1) * R2_ALPHA_2) % 1;
  const y = 1 - 2 * u;
  const r = Math.sqrt(Math.max(0, 1 - y * y));
  const theta = v * Math.PI * 2;
  return { x: Math.cos(theta) * r, y, z: Math.sin(theta) * r };
}

export function separateClusterCenters3d(items, gap = 52) {
  for (let pass = 0; pass < 60; pass++) {
    let moved = false;
    for (let i = 0; i < items.length; i++) {
      for (let j = i + 1; j < items.length; j++) {
        const a = items[i], b = items[j];
        let dx = b.x - a.x, dy = b.y - a.y, dz = b.z - a.z;
        let dist = Math.hypot(dx, dy, dz);
        const minDist = a.r + b.r + gap;
        if (dist >= minDist) continue;
        if (dist < 1e-4) { dx = 1; dy = 0; dz = 0; dist = 1; }
        const push = ((minDist - dist) / dist) * 0.52;
        a.x -= dx * push; a.y -= dy * push; a.z -= dz * push;
        b.x += dx * push; b.y += dy * push; b.z += dz * push;
        moved = true;
      }
    }
    if (!moved) break;
  }
}

export function separateClusterCenters2d(items, gap = 38) {
  for (let pass = 0; pass < 140; pass++) {
    let moved = false;
    for (let i = 0; i < items.length; i++) {
      for (let j = i + 1; j < items.length; j++) {
        const a = items[i], b = items[j];
        let dx = b.x - a.x, dy = b.y - a.y;
        let dist = Math.hypot(dx, dy);
        const minDist = a.r + b.r + gap;
        if (dist >= minDist) continue;
        if (dist < 1e-4) {
          const ang = (i * 1.7 + j * 0.9);
          dx = Math.cos(ang);
          dy = Math.sin(ang);
          dist = 1;
        }
        const push = ((minDist - dist) / dist) * 0.54;
        a.x -= dx * push; a.y -= dy * push;
        b.x += dx * push; b.y += dy * push;
        moved = true;
      }
    }
    if (!moved) break;
  }
}

export function relaxAndClampMembers(members, center, maxR, use3d) {
  const count = members.length;
  if (count <= 1) return;
  const minRatio = Math.max(0.28, 1 / (1 + Math.sqrt(count / 36)));
  const iterations = use3d ? 8 : 6;

  for (let iter = 0; iter < iterations; iter++) {
    for (let i = 0; i < count; i++) {
      const a = members[i];
      const pa = use3d ? a.pos3d : a.pos2d;
      for (let j = i + 1; j < count; j++) {
        const b = members[j];
        const pb = use3d ? b.pos3d : b.pos2d;
        const dx = pb.x - pa.x, dy = pb.y - pa.y;
        const dz = use3d ? pb.z - pa.z : 0;
        const dist = Math.hypot(dx, dy, dz) || 0.5;
        const minDist = Math.max(9, (a.radius + b.radius) * minRatio);
        if (dist >= minDist) continue;
        const f = ((minDist - dist) / dist) * 0.2;
        pa.x -= dx * f; pa.y -= dy * f;
        pb.x += dx * f; pb.y += dy * f;
        if (use3d) { pa.z -= dz * f; pb.z += dz * f; }
      }
    }
  }

  for (const n of members) {
    const pos = use3d ? n.pos3d : n.pos2d;
    const dx = pos.x - center.x, dy = pos.y - center.y;
    const dz = use3d ? pos.z - center.z : 0;
    const dist = Math.hypot(dx, dy, dz);
    if (dist > maxR && dist > 1e-4) {
      const s = maxR / dist;
      pos.x = center.x + dx * s;
      pos.y = center.y + dy * s;
      if (use3d) pos.z = center.z + dz * s;
    }
  }
}

function layoutClusters3d(groups) {
  const clusterCount = groups.length;
  const globeRadii = new Map();
  let maxGlobeR = 40;

  for (const [key, members] of groups) {
    const m = members.length;
    const globeR = clusterCount <= 1
      ? Math.max(130, 52 + Math.cbrt(m) * 44)
      : (m <= 1 ? 26 : Math.round(32 + Math.cbrt(m) * 34));
    globeRadii.set(key, globeR);
    if (globeR > maxGlobeR) maxGlobeR = globeR;
  }

  const sphereR = clusterCount <= 1 ? 0 : Math.max(220, maxGlobeR * 1.35 + Math.sqrt(clusterCount) * 82);
  const centerItems = groups.map(([key], cIdx) => {
    const pt = fibonacciSpherePoint(cIdx, clusterCount, sphereR);
    return { key, x: pt.x, y: pt.y, z: pt.z, r: globeRadii.get(key) };
  });
  if (clusterCount > 1) separateClusterCenters3d(centerItems, 52);

  const centroids = new Map();
  groups.forEach(([key, members], cIdx) => {
    const center = { x: centerItems[cIdx].x, y: centerItems[cIdx].y, z: centerItems[cIdx].z };
    const globeR = globeRadii.get(key);
    const fillR = globeR * 0.96;
    centroids.set(key, center);

    members.forEach((n, mIdx) => {
      const normR = members.length <= 1 ? 0 : (mIdx === 0 ? 0.06 : Math.cbrt((mIdx + 0.5) / members.length));
      const localR = normR * fillR;
      const dir = unitSphereDirection(mIdx, members.length);
      n.pos3d = {
        x: center.x + dir.x * localR,
        y: center.y + dir.y * localR,
        z: center.z + dir.z * localR
      };
    });
    relaxAndClampMembers(members, center, fillR, true);
  });

  return { sphereR, centroids };
}

function layoutClusters2d(groups) {
  const clusterCount = groups.length;
  const islandRadii = new Map();
  let totalSpan = 0;

  for (const [key, members] of groups) {
    const m = members.length;
    const step = m > 36 ? 15.5 : 22;
    const islandR = m <= 1 ? 34 : Math.round(28 + Math.sqrt(m) * step + 18);
    islandRadii.set(key, islandR);
    totalSpan += islandR * 2 + 40;
  }

  const ringR = clusterCount <= 1 ? 0 : Math.max(220, (totalSpan / (Math.PI * 2)) * 1.16);
  let cursorSpan = 0;
  const centerItems = groups.map(([key]) => {
    const r = islandRadii.get(key);
    const midSpan = cursorSpan + r + 20;
    cursorSpan += r * 2 + 40;
    const angle = (midSpan / Math.max(1, totalSpan)) * Math.PI * 2 - Math.PI / 2;
    return {
      key,
      r,
      angle,
      x: clusterCount <= 1 ? 0 : Math.cos(angle) * ringR,
      y: clusterCount <= 1 ? 0 : Math.sin(angle) * ringR
    };
  });
  if (clusterCount > 1) separateClusterCenters2d(centerItems, 40);

  const centroids = new Map();
  groups.forEach(([key, members], cIdx) => {
    const item = centerItems[cIdx];
    const center = { x: item.x, y: item.y };
    const fillR = item.r - 14;
    centroids.set(key, center);

    members.forEach((n, mIdx) => {
      const rNorm = members.length <= 1 ? 0 : (mIdx === 0 ? 0 : Math.sqrt((mIdx + 0.5) / members.length));
      const dist = rNorm * fillR;
      const theta = mIdx * GOLDEN_ANGLE + item.angle;
      n.pos2d = { x: center.x + Math.cos(theta) * dist, y: center.y + Math.sin(theta) * dist, z: 0 };
    });
    relaxAndClampMembers(members, center, fillR, false);
  });

  return { ringR, centroids, islandRadii };
}

function placeOrphans(orphans, sphereR, ringR) {
  const orphan3dR = Math.max(sphereR * 1.55, 340);
  const orphan2dR = Math.max(ringR * 1.65, 420);
  orphans.forEach((n, idx) => {
    n.pos3d = fibonacciSpherePoint(idx, Math.max(orphans.length, 2), orphan3dR);
    const theta = idx * GOLDEN_ANGLE;
    const r2 = orphan2dR + Math.sqrt(idx + 1) * 22;
    n.pos2d = { x: Math.cos(theta) * r2, y: Math.sin(theta) * r2, z: 0 };
  });
}

function computeClusterMetadata(groups, colorByCluster, centroids3d, centroids2d, islandRadii) {
  return groups.map(([key, members]) => {
    const c3 = { ...(centroids3d.get(key) || { x: 0, y: 0, z: 0 }) };
    const c2 = { ...(centroids2d.get(key) || { x: 0, y: 0 }) };
    let maxDist3 = 20;
    for (const n of members) {
      maxDist3 = Math.max(maxDist3, Math.hypot(n.pos3d.x - c3.x, n.pos3d.y - c3.y, n.pos3d.z - c3.z));
    }
    return {
      key,
      label: key,
      color: colorByCluster.get(key) || CLUSTER_PALETTE[0],
      count: members.length,
      memberIds: new Set(members.map(m => m.id)),
      center3d: c3,
      radius3d: Math.max(28, Math.round(maxDist3 + 8)),
      center2d: c2,
      radius2d: islandRadii.get(key) || 38
    };
  });
}

export function layoutFileGraph(rawNodes = [], rawEdges = []) {
  const nodeMap = new Map();
  const groupBuckets = new Map();

  for (const raw of rawNodes) {
    const filePath = raw.file || raw.path || raw.id || '';
    const deg = (raw.in_degree || 0) + (raw.out_degree || 0);
    const radius = calcFileNodeRadius(raw.loc, raw.total_symbols ?? raw.symbol_count ?? 0);
    const clusterKey = extractModuleCluster(filePath);
    const node = {
      ...raw,
      deg,
      isOrphan: deg === 0,
      radius,
      clusterKey,
      clusterColor: CLUSTER_PALETTE[0],
      x: 0, y: 0, z: 0,
      pos3d: { x: 0, y: 0, z: 0 },
      pos2d: { x: 0, y: 0, z: 0 }
    };
    nodeMap.set(raw.id, node);
    if (!node.isOrphan) {
      if (!groupBuckets.has(clusterKey)) groupBuckets.set(clusterKey, []);
      groupBuckets.get(clusterKey).push(node);
    }
  }

  const groups = Array.from(groupBuckets.entries())
    .sort((a, b) => b[1].length - a[1].length || a[0].localeCompare(b[0]));

  const colorByCluster = new Map();
  groups.forEach(([key, members], idx) => {
    const color = CLUSTER_PALETTE[idx % CLUSTER_PALETTE.length];
    colorByCluster.set(key, color);
    members.sort((a, b) => b.deg - a.deg || String(a.id).localeCompare(String(b.id)));
    members.forEach((m) => { m.clusterColor = color; });
  });

  const nodeArr = Array.from(nodeMap.values());
  const connected = nodeArr.filter(n => !n.isOrphan);
  const orphans = nodeArr.filter(n => n.isOrphan);
  orphans.forEach((n) => { n.clusterColor = colorByCluster.get(n.clusterKey) || '#64748b'; });

  const { sphereR, centroids: centroids3d } = layoutClusters3d(groups, connected.length);
  const { ringR, centroids: centroids2d, islandRadii } = layoutClusters2d(groups, connected.length);
  placeOrphans(orphans, sphereR, ringR);

  for (const n of nodeArr) {
    n.x = n.pos3d.x;
    n.y = n.pos3d.y;
    n.z = n.pos3d.z;
  }

  const clusters = computeClusterMetadata(groups, colorByCluster, centroids3d, centroids2d, islandRadii);
  const edgeList = rawEdges.map((e, idx) => ({ ...e, offset: (idx * 0.17) % 1.0 }));
  return { nodeMap, nodeArr, edgeList, clusters };
}
