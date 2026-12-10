import assert from 'node:assert/strict';
import test from 'node:test';

import {
  clampZoom,
  createCameraState,
  fitCameraToPoints,
  focusCameraOnPoint,
  hitTestProjected,
  projectPoint,
  projectSphere,
  stepCamera
} from '../../js/render/graph3dEngine.js';
import {
  calcFileNodeRadius,
  extractModuleCluster,
  layoutFileGraph
} from '../../js/render/fileGraphLayout.js';
import {
  computeDensityNodeScale,
  disambiguateFileLabels,
  extractFileBasename,
  selectVisibleFileLabels
} from '../../js/render/fileGraphLabels.js';

test('extractModuleCluster groups container subdirectories and top-level dirs', () => {
  assert.equal(extractModuleCluster('src/mcp/tools/router.rs'), 'src/mcp');
  assert.equal(extractModuleCluster('src\\dashboard_src\\js\\render\\graphView.js'), 'src/dashboard_src');
  assert.equal(extractModuleCluster('scripts/sync-version.py'), 'scripts');
  assert.equal(extractModuleCluster('README.md'), 'root');
});

test('calcFileNodeRadius remains bounded between 12 and 34', () => {
  assert.equal(calcFileNodeRadius(0, 0), 12);
  assert.equal(calcFileNodeRadius(100000, 1000), 34);
});

test('layoutFileGraph separates module clusters cleanly in 3D and 2D with zero NaNs', () => {
  const rawNodes = [
    { id: 'src/mcp/router.rs', path: 'src/mcp/router.rs', loc: 210, in_degree: 1, out_degree: 3 },
    { id: 'src/mcp/pipeline.rs', path: 'src/mcp/pipeline.rs', loc: 180, in_degree: 2, out_degree: 1 },
    { id: 'src/context/graph.rs', path: 'src/context/graph.rs', loc: 300, in_degree: 3, out_degree: 1 },
    { id: 'src/context/storage.rs', path: 'src/context/storage.rs', loc: 260, in_degree: 3, out_degree: 0 },
    { id: 'src/dashboard/server.rs', path: 'src/dashboard/server.rs', loc: 150, in_degree: 0, out_degree: 2 },
    { id: 'src/dashboard/query.rs', path: 'src/dashboard/query.rs', loc: 120, in_degree: 1, out_degree: 1 },
    { id: 'scripts/orphan.py', path: 'scripts/orphan.py', loc: 40, in_degree: 0, out_degree: 0 }
  ];
  const rawEdges = [
    { source: 'src/mcp/router.rs', target: 'src/mcp/pipeline.rs', weight: 2 },
    { source: 'src/mcp/router.rs', target: 'src/context/graph.rs', weight: 1 },
    { source: 'src/mcp/pipeline.rs', target: 'src/context/storage.rs', weight: 1 },
    { source: 'src/dashboard/server.rs', target: 'src/dashboard/query.rs', weight: 1 },
    { source: 'src/dashboard/query.rs', target: 'src/context/storage.rs', weight: 2 }
  ];

  const { nodeMap, nodeArr, clusters } = layoutFileGraph(rawNodes, rawEdges);
  assert.equal(nodeArr.length, 7);
  assert.equal(clusters.length, 3);

  for (const n of nodeArr) {
    for (const v of [n.pos3d.x, n.pos3d.y, n.pos3d.z, n.pos2d.x, n.pos2d.y]) {
      assert.ok(Number.isFinite(v), `Expected finite coordinate for ${n.id}`);
    }
  }

  const d3 = Math.hypot(
    clusters[0].center3d.x - clusters[1].center3d.x,
    clusters[0].center3d.y - clusters[1].center3d.y,
    clusters[0].center3d.z - clusters[1].center3d.z
  );
  const d2 = Math.hypot(
    clusters[0].center2d.x - clusters[1].center2d.x,
    clusters[0].center2d.y - clusters[1].center2d.y
  );
  assert.ok(d3 > 150, `Expected separated 3D cluster centroids, got ${d3}`);
  assert.ok(d2 > 150, `Expected separated 2D cluster centroids, got ${d2}`);

  const orphan = nodeMap.get('scripts/orphan.py');
  assert.equal(orphan.isOrphan, true);
  assert.ok(Math.hypot(orphan.pos3d.x, orphan.pos3d.y, orphan.pos3d.z) >= 270);
});

test('layoutFileGraph handles empty, all-orphan, 1-cluster, and 2-cluster edge cases', () => {
  const empty = layoutFileGraph([], []);
  assert.equal(empty.nodeArr.length, 0);
  assert.equal(empty.clusters.length, 0);

  const allOrphan = layoutFileGraph([
    { id: 'a.rs', loc: 20, in_degree: 0, out_degree: 0 },
    { id: 'b.rs', loc: 30, in_degree: 0, out_degree: 0 }
  ], []);
  assert.equal(allOrphan.nodeArr.length, 2);
  assert.equal(allOrphan.clusters.length, 0);
  allOrphan.nodeArr.forEach(n => assert.ok(Number.isFinite(n.pos3d.x) && Number.isFinite(n.pos2d.x)));

  const singleCluster = layoutFileGraph([
    { id: 'src/mcp/a.rs', in_degree: 1, out_degree: 0 },
    { id: 'src/mcp/b.rs', in_degree: 0, out_degree: 1 }
  ], [{ source: 'src/mcp/b.rs', target: 'src/mcp/a.rs' }]);
  assert.equal(singleCluster.clusters.length, 1);

  const twoClusters = layoutFileGraph([
    { id: 'src/mcp/a.rs', in_degree: 1, out_degree: 0 },
    { id: 'src/context/b.rs', in_degree: 0, out_degree: 1 }
  ], [{ source: 'src/context/b.rs', target: 'src/mcp/a.rs' }]);
  assert.equal(twoClusters.clusters.length, 2);
  const horizDist = Math.hypot(
    twoClusters.clusters[0].center3d.x - twoClusters.clusters[1].center3d.x,
    twoClusters.clusters[0].center3d.z - twoClusters.clusters[1].center3d.z
  );
  assert.ok(horizDist > 100, `Expected 2 clusters separated horizontally, got ${horizDist}`);
});

test('graph3dEngine focuses target point to front center and uses shortest yaw path', () => {
  const cam = createCameraState({ mode: '3d', yaw: 3.0, pitch: 0.1 });
  fitCameraToPoints(cam, [{ x: 220, y: -60, z: -180, radius: 16 }], 800, 600, true);

  focusCameraOnPoint(cam, 220, -60, -180, 1.4);
  for (let i = 0; i < 60; i++) stepCamera(cam, 0.2);

  const proj = projectPoint(220, -60, -180, cam, 800, 600);
  assert.ok(Math.abs(proj.sx - 400) < 2, `Expected projected sx near center 400, got ${proj.sx}`);
  assert.ok(Math.abs(proj.sy - 300) < 2, `Expected projected sy near center 300, got ${proj.sy}`);
  assert.ok(proj.sz > 0, `Expected focused node in front of camera (sz > 0), got ${proj.sz}`);

  const camWrap = createCameraState({ mode: '3d', yaw: 3.0 });
  camWrap.targetYaw = -3.0;
  stepCamera(camWrap, 0.5);
  assert.ok(camWrap.yaw > 3.0, `Expected yaw wrap forward past pi, got ${camWrap.yaw}`);
});

test('telephoto 3D zoom remains stable without near-plane clipping and clampZoom enforces bounds', () => {
  assert.equal(clampZoom('3d', 0.05), 0.35);
  assert.equal(clampZoom('3d', 10), 3.2);
  assert.equal(clampZoom('2d', 0.05), 0.15);
  assert.equal(clampZoom('2d', 10), 3.5);

  const cam = createCameraState({ mode: '3d', yaw: 0, pitch: 0 });
  fitCameraToPoints(cam, [{ x: 0, y: 0, z: 260, radius: 20 }], 800, 600, true);
  const baseProj = projectPoint(0, 0, cam.sceneRadius, cam, 800, 600);
  cam.zoom = 3.2;
  const zoomedProj = projectPoint(0, 0, cam.sceneRadius, cam, 800, 600);

  assert.ok(Number.isFinite(zoomedProj.scale));
  const ratio = zoomedProj.scale / baseProj.scale;
  assert.ok(Math.abs(ratio - 3.2) < 0.01, `Expected linear telephoto zoom ratio ~3.2, got ${ratio}`);

  cam.mode = '2d';
  fitCameraToPoints(cam, [{ x: -100, y: -50, radius: 15 }, { x: 100, y: 50, radius: 15 }], 800, 600, true);
  assert.ok(cam.zoom > 0.15 && cam.zoom <= 1.4);
  cam.mode = '3d';
  fitCameraToPoints(cam, [{ x: 120, y: 40, z: -80, radius: 15 }], 800, 600, true);
  assert.equal(cam.zoom, 1.0);
});

test('projectPoint supports 2D mode and hitTestProjected respects front-to-back order', () => {
  const cam2d = createCameraState({ mode: '2d', zoom: 1.5, panX: 20, panY: -10 });
  const p = projectPoint(100, 40, 250, cam2d, 800, 600);
  assert.equal(p.sx, 400 + 20 + 150);
  assert.equal(p.sy, 300 - 10 + 60);
  assert.equal(p.sz, 0);

  const hit = hitTestProjected(
    [
      { id: 'front', sx: 100, sy: 100, sRadius: 12 },
      { id: 'back', sx: 102, sy: 101, sRadius: 14 }
    ],
    101,
    101,
    5
  );
  assert.equal(hit?.id, 'front');
});

test('extractFileBasename and disambiguateFileLabels preserve unique names and disambiguate collisions', () => {
  const win = extractFileBasename({ id: 'a', label: 'shared\\auth\\rbac.go' });
  assert.equal(win.baseName, 'rbac.go');
  assert.equal(win.parentName, 'auth');

  const map = disambiguateFileLabels([
    { id: '1', label: 'shared/auth/model.go' },
    { id: '2', label: 'shared/formtemplate/model.go' },
    { id: '3', label: 'user-management/web/router.go' }
  ]);
  assert.equal(map.get('1'), 'auth/model.go');
  assert.equal(map.get('2'), 'formtemplate/model.go');
  assert.equal(map.get('3'), 'router.go');
});

test('computeDensityNodeScale shrinks dense 480-node graphs and recovers on zoom or isolation', () => {
  const small = computeDensityNodeScale(20, 1.0, false);
  const dense = computeDensityNodeScale(480, 1.0, false);
  const zoomed = computeDensityNodeScale(480, 2.0, false);
  const isolated = computeDensityNodeScale(480, 1.0, true);

  assert.equal(small, 1.0);
  assert.ok(dense >= 0.34 && dense <= 0.45, `Expected dense shrink around ~0.36, got ${dense}`);
  assert.ok(zoomed > dense, 'Zooming in should enlarge dense nodes');
  assert.ok(isolated > dense, 'Isolated mode should use larger node scale');
});

test('selectVisibleFileLabels enforces hub cap and avoids collisions with cluster titles and labels', () => {
  const reserved = [{ x1: 90, y1: 95, x2: 190, y2: 115 }];
  const nodes = [];
  for (let i = 0; i < 30; i++) {
    nodes.push({
      id: `mod${i % 4}/f${i}.go`,
      label: `mod${i % 4}/f${i}.go`,
      clusterKey: `mod${i % 4}`,
      deg: 30 - i,
      depthNorm: 0.8,
      sx: i === 0 ? 120 : 60 + (i % 5) * 110,
      sy: i === 0 ? 100 : 140 + Math.floor(i / 5) * 30,
      sRadius: 5
    });
  }

  const chosen = selectVisibleFileLabels(nodes, {
    selectedId: nodes[10].id,
    reservedBoxes: reserved,
    maxOverviewLabels: 14
  });

  assert.ok(chosen.length <= 15, `Expected bounded labels, got ${chosen.length}`);
  assert.ok(chosen.some((l) => l.node.id === nodes[10].id), 'Selected node must always keep its label');
  assert.ok(!chosen.some((l) => l.node.id === nodes[0].id), 'Label colliding with cluster title box must be culled');
});

test('layoutFileGraph separates 2D hubs without overlap and fills 3D hub globes evenly on 480 nodes', () => {
  const counts = [
    ['virdi-gateway-standalone', 148],
    ['user-management', 118],
    ['admin-playground', 78],
    ['shared', 62],
    ['landing-gateway', 54],
    ['dev-docker', 20]
  ];
  const rawNodes = [];
  const rawEdges = [];

  for (const [mod, count] of counts) {
    const startIdx = rawNodes.length;
    for (let i = 0; i < count; i++) {
      const id = `${mod}/internal/file_${i}.go`;
      rawNodes.push({ id, path: id, loc: 80 + i * 3, in_degree: i === 0 ? 12 : 1, out_degree: 1 });
      if (i > 0) rawEdges.push({ source: id, target: rawNodes[startIdx].id, weight: 1 });
    }
  }

  const { clusters, nodeMap } = layoutFileGraph(rawNodes, rawEdges);
  assert.equal(clusters.length, 6);

  // 2D Hubs must not overlap each other
  for (let i = 0; i < clusters.length; i++) {
    for (let j = i + 1; j < clusters.length; j++) {
      const a = clusters[i];
      const b = clusters[j];
      const dist = Math.hypot(a.center2d.x - b.center2d.x, a.center2d.y - b.center2d.y);
      assert.ok(
        dist >= a.radius2d + b.radius2d - 0.5,
        `2D clusters ${a.key} and ${b.key} overlapped: dist=${dist} < ${a.radius2d + b.radius2d}`
      );
    }
    for (const id of clusters[i].memberIds) {
      const n = nodeMap.get(id);
      const d2 = Math.hypot(n.pos2d.x - clusters[i].center2d.x, n.pos2d.y - clusters[i].center2d.y);
      assert.ok(d2 <= clusters[i].radius2d, `Member ${id} escaped 2D hub boundary: ${d2} > ${clusters[i].radius2d}`);
    }
  }

  // 3D largest Hub globe must be filled volumetrically across core, mid, and outer shells
  const main = clusters[0];
  let core = 0, mid = 0, outer = 0, maxR3 = 0;
  for (const id of main.memberIds) {
    const n = nodeMap.get(id);
    const ratio = Math.hypot(n.pos3d.x - main.center3d.x, n.pos3d.y - main.center3d.y, n.pos3d.z - main.center3d.z) / main.radius3d;
    maxR3 = Math.max(maxR3, ratio);
    if (ratio < 0.45) core++;
    else if (ratio < 0.78) mid++;
    else outer++;
  }
  assert.ok(core >= 8 && mid >= 25 && outer >= 40, `Expected uniform 3D fill, got core=${core} mid=${mid} outer=${outer}`);
  assert.ok(maxR3 >= 0.78, `Expected snug outer ring without blank gap, got maxR3=${maxR3}`);
});

test('fitCameraToPoints custom fitFactor produces tighter framing than default', () => {
  const pts = [{ x: 220, y: 120, z: -90, radius: 20 }];
  const camDefault = createCameraState({ mode: '3d' });
  const camTight = createCameraState({ mode: '3d' });
  fitCameraToPoints(camDefault, pts, 900, 640, true);
  fitCameraToPoints(camTight, pts, 900, 640, true, 1.58);

  const pDefault = projectPoint(220, 120, -90, camDefault, 900, 640);
  const pTight = projectPoint(220, 120, -90, camTight, 900, 640);
  assert.ok(pTight.scale > pDefault.scale * 1.4, `Expected custom fitFactor to enlarge view (${pTight.scale} vs ${pDefault.scale})`);
});

test('3D globes fill all axes symmetrically and remain bounded inside projectSphere across camera viewpoints', () => {
  const counts = [
    ['Android-App', 358],
    ['Master', 92],
    ['backend', 69]
  ];
  const rawNodes = [];
  const rawEdges = [];
  for (const [mod, count] of counts) {
    const start = rawNodes.length;
    for (let i = 0; i < count; i++) {
      const id = `${mod}/file_${i}.kt`;
      rawNodes.push({ id, path: id, loc: 80 + i, in_degree: i === 0 ? 10 : 1, out_degree: 1 });
      if (i > 0) rawEdges.push({ source: id, target: rawNodes[start].id, weight: 1 });
    }
  }

  const { clusters, nodeMap, nodeArr } = layoutFileGraph(rawNodes, rawEdges);
  for (const c of clusters) {
    let minX = Infinity, maxX = -Infinity;
    let minY = Infinity, maxY = -Infinity;
    let minZ = Infinity, maxZ = -Infinity;
    const outerOctants = new Set();
    for (const id of c.memberIds) {
      const n = nodeMap.get(id);
      const dx = n.pos3d.x - c.center3d.x;
      const dy = n.pos3d.y - c.center3d.y;
      const dz = n.pos3d.z - c.center3d.z;
      minX = Math.min(minX, dx); maxX = Math.max(maxX, dx);
      minY = Math.min(minY, dy); maxY = Math.max(maxY, dy);
      minZ = Math.min(minZ, dz); maxZ = Math.max(maxZ, dz);
      if (Math.hypot(dx, dy, dz) / c.radius3d >= 0.65) {
        outerOctants.add((dx >= 0 ? 1 : 0) | (dy >= 0 ? 2 : 0) | (dz >= 0 ? 4 : 0));
      }
    }
    const r = c.radius3d;
    assert.ok(minX / r <= -0.75 && maxX / r >= 0.75, `${c.key} asymmetric X: [${(minX / r).toFixed(2)}, ${(maxX / r).toFixed(2)}]`);
    assert.ok(minY / r <= -0.75 && maxY / r >= 0.75, `${c.key} asymmetric Y: [${(minY / r).toFixed(2)}, ${(maxY / r).toFixed(2)}]`);
    assert.ok(minZ / r <= -0.75 && maxZ / r >= 0.75, `${c.key} asymmetric Z: [${(minZ / r).toFixed(2)}, ${(maxZ / r).toFixed(2)}]`);
    assert.equal(outerOctants.size, 8, `${c.key} should populate all 8 outer octants, got ${outerOctants.size}`);
  }

  const W = 900, H = 560;
  const cam = createCameraState({ mode: '3d', fov: 640 });
  const fitPts = nodeArr.map((n) => ({ ...n.pos3d, radius: n.radius }));
  for (const c of clusters) fitPts.push({ ...c.center3d, radius: c.radius3d + 18 });
  fitCameraToPoints(cam, fitPts, W, H, true, 1.58);

  for (const yaw of [-2.4, -0.45, 0, 1.2, 2.5]) {
    for (const pitch of [-1.25, -0.6, 0, 0.28, 0.6, 1.25]) {
      cam.yaw = yaw;
      cam.pitch = pitch;
      for (const c of clusters) {
        const guide = projectSphere(c.center3d.x, c.center3d.y, c.center3d.z, c.radius3d * 1.02, cam, W, H);
        let minDx = Infinity, maxDx = -Infinity, minDy = Infinity, maxDy = -Infinity;
        let maxRadialDist = 0;
        for (const id of c.memberIds) {
          const n = nodeMap.get(id);
          const pn = projectPoint(n.pos3d.x, n.pos3d.y, n.pos3d.z, cam, W, H);
          const dx = (pn.sx - guide.sx) / guide.screenR;
          const dy = (pn.sy - guide.sy) / guide.screenR;
          minDx = Math.min(minDx, dx); maxDx = Math.max(maxDx, dx);
          minDy = Math.min(minDy, dy); maxDy = Math.max(maxDy, dy);
          maxRadialDist = Math.max(maxRadialDist, Math.hypot(dx, dy));
        }
        const minReach = Math.min(-minDx, maxDx, -minDy, maxDy);
        assert.ok(maxRadialDist <= 1.0, `${c.key} escaped sphere guide at yaw=${yaw} pitch=${pitch}: ${maxRadialDist}`);
        assert.ok(minReach >= 0.70, `${c.key} left blank gap at yaw=${yaw} pitch=${pitch}: minReach=${minReach}`);
      }
    }
  }
});
