import assert from 'node:assert/strict';
import test from 'node:test';

import {
  calcFunctionNodeRadius,
  layoutFunctionDrilldown
} from '../../js/render/functionDrilldownLayout.js';
import {
  POD_GROUP_THRESHOLD,
  findPodIdForNode,
  resolveDrilldownDisplay
} from '../../js/render/functionDrilldownPods.js';
import { buildAdjacencyMap } from '../../js/render/graph3dEngine.js';

test('single-file 2D layout places incoming, line-ordered internal, and outgoing in 3 distinct columns', () => {
  const rawNodes = [
    { id: 'ext:caller', name: 'caller', file: 'src/cli.rs', start_line: 10, is_external: true, scope: 'external', loc: 25 },
    { id: 'int:b', name: 'beta', file: 'src/router.rs', start_line: 90, is_external: false, scope: 'internal', loc: 40 },
    { id: 'int:a', name: 'alpha', file: 'src/router.rs', start_line: 20, is_external: false, scope: 'internal', loc: 60 },
    { id: 'int:c', name: 'gamma', file: 'src/router.rs', start_line: 150, is_external: false, scope: 'internal', loc: 30 },
    { id: 'ext:callee', name: 'callee', file: 'src/storage.rs', start_line: 55, is_external: true, scope: 'external', loc: 35 }
  ];
  const rawEdges = [
    { source: 'ext:caller', target: 'int:a', direction: 'incoming', weight: 1 },
    { source: 'int:a', target: 'int:b', direction: 'internal', weight: 1 },
    { source: 'int:b', target: 'int:c', direction: 'internal', weight: 1 },
    { source: 'int:c', target: 'ext:callee', direction: 'outgoing', weight: 2 }
  ];

  const layout = layoutFunctionDrilldown('src/router.rs', rawNodes, rawEdges);
  const { nodeMap, containerBox, colX, isAllMode } = layout;
  assert.equal(isAllMode, false);
  assert.ok(colX >= 280);
  assert.ok(containerBox && containerBox.w >= 210 && containerBox.h >= 130);
  assert.equal(layout.internalCount, 3);
  assert.equal(layout.incomingCount, 1);
  assert.equal(layout.outgoingCount, 1);
  assert.ok(typeof layout.incomingTopY === 'number');
  assert.ok(typeof layout.outgoingTopY === 'number');
  assert.ok(layout.helixR > 0);

  const caller = nodeMap.get('ext:caller');
  const alpha = nodeMap.get('int:a');
  const beta = nodeMap.get('int:b');
  const gamma = nodeMap.get('int:c');
  const callee = nodeMap.get('ext:callee');

  assert.equal(caller.role, 'incoming');
  assert.equal(callee.role, 'outgoing');
  assert.ok(caller.pos2d.x < containerBox.x);
  assert.ok(callee.pos2d.x > containerBox.x + containerBox.w);

  assert.ok(alpha.pos2d.y < beta.pos2d.y);
  assert.ok(beta.pos2d.y < gamma.pos2d.y);
  assert.ok(beta.pos2d.y - alpha.pos2d.y >= 64);
  assert.ok(gamma.pos2d.y - beta.pos2d.y >= 64);

  assert.ok(caller.pos3d.x <= -145);
  assert.ok(callee.pos3d.x >= 145);
});

test('large file (>16 internal functions) uses 220px subcolumns and encloses bottom labels cleanly', () => {
  const rawNodes = Array.from({ length: 20 }, (_, i) => ({
    id: `int:fn${i}`,
    name: `long_function_name_${i}`,
    file: 'src/large.rs',
    start_line: (i + 1) * 10,
    is_external: false,
    scope: 'internal',
    loc: 50
  }));
  const layout = layoutFunctionDrilldown('src/large.rs', rawNodes, []);
  const { nodeArr, containerBox } = layout;
  assert.equal(layout.internalCount, 20);
  assert.equal(layout.incomingTopY, null);
  assert.equal(layout.outgoingTopY, null);

  const xValues = new Set(nodeArr.map(n => n.pos2d.x));
  assert.deepEqual([...xValues].sort((a, b) => a - b), [-110, 110]);

  // Same-column vertical spacing >= 64px and bottom clearance >= 42px
  const leftCol = nodeArr.filter(n => n.pos2d.x === -110).sort((a, b) => a.pos2d.y - b.pos2d.y);
  for (let i = 1; i < leftCol.length; i++) {
    assert.ok(leftCol[i].pos2d.y - leftCol[i - 1].pos2d.y >= 64);
  }
  const bottomNode = leftCol[leftCol.length - 1];
  assert.ok((containerBox.y + containerBox.h) - (bottomNode.pos2d.y + bottomNode.radius) >= 42);
});

test('bidirectional and zero-edge external functions are classified deterministically without duplication', () => {
  const rawNodes = [
    { id: 'int:hub', name: 'hub', file: 'src/a.rs', start_line: 10, is_external: false, scope: 'internal' },
    { id: 'ext:peer', name: 'peer', file: 'src/b.rs', start_line: 20, is_external: true, scope: 'external' },
    { id: 'ext:loose', name: 'loose', file: 'src/c.rs', start_line: 30, is_external: true, scope: 'external' }
  ];
  const rawEdges = [
    { source: 'ext:peer', target: 'int:hub', weight: 3 },
    { source: 'int:hub', target: 'ext:peer', weight: 1 }
  ];

  const { nodeArr, nodeMap } = layoutFunctionDrilldown('src/a.rs', rawNodes, rawEdges);
  assert.equal(nodeArr.length, 3);
  const peer = nodeMap.get('ext:peer');
  assert.equal(peer.isBidirectional, true);
  assert.equal(peer.role, 'incoming');
  assert.equal(nodeMap.get('ext:loose').role, 'outgoing');
});

test('all-files mode handles empty, single-file, and multi-file cluster layouts cleanly', () => {
  const emptyAll = layoutFunctionDrilldown('all', [], []);
  assert.equal(emptyAll.isAllMode, true);
  assert.equal(emptyAll.clusters.length, 0);

  const oneFileAll = layoutFunctionDrilldown('all', [
    { id: 'a1', name: 'a1', file: 'src/only.rs', loc: 20 },
    { id: 'a2', name: 'a2', file: 'src/only.rs', loc: 25 }
  ], [{ source: 'a1', target: 'a2' }]);
  assert.equal(oneFileAll.clusters.length, 1);

  const multiAll = layoutFunctionDrilldown('all', [
    { id: 'f1', name: 'fn1', file: 'src/mcp/a.rs', loc: 30 },
    { id: 'f2', name: 'fn2', file: 'src/mcp/a.rs', loc: 40 },
    { id: 'f3', name: 'fn3', file: 'src/context/b.rs', loc: 50 },
    { id: 'f4', name: 'fn4', file: 'src/context/b.rs', loc: 60 }
  ], [
    { source: 'f1', target: 'f3', direction: 'outgoing', weight: 1 },
    { source: 'f2', target: 'f4', direction: 'outgoing', weight: 1 }
  ]);
  assert.equal(multiAll.clusters.length, 2);
  for (const n of multiAll.nodeArr) {
    for (const v of [n.pos3d.x, n.pos3d.y, n.pos3d.z, n.pos2d.x, n.pos2d.y]) {
      assert.ok(Number.isFinite(v));
    }
  }
  const d3 = Math.hypot(
    multiAll.clusters[0].center3d.x - multiAll.clusters[1].center3d.x,
    multiAll.clusters[0].center3d.y - multiAll.clusters[1].center3d.y,
    multiAll.clusters[0].center3d.z - multiAll.clusters[1].center3d.z
  );
  const d2 = Math.hypot(
    multiAll.clusters[0].center2d.x - multiAll.clusters[1].center2d.x,
    multiAll.clusters[0].center2d.y - multiAll.clusters[1].center2d.y
  );
  assert.ok(d3 > 100);
  assert.ok(d2 > 100);
});

test('handles empty file and calcFunctionNodeRadius bounds safely', () => {
  const empty = layoutFunctionDrilldown('src/empty.rs', [], []);
  assert.equal(empty.nodeArr.length, 0);
  assert.equal(empty.isAllMode, false);
  assert.equal(empty.internalCount, 0);
  assert.ok(empty.containerBox.w >= 210);

  assert.ok(calcFunctionNodeRadius(0, true) >= 11);
  assert.ok(calcFunctionNodeRadius(100000, true) <= 20);
  assert.ok(calcFunctionNodeRadius(0, false) >= 10);
  assert.ok(calcFunctionNodeRadius(100000, false) <= 18);
});

test('dense single-file calls collapse into File Pods, expand on pod selection, and isolate 1-hop on internal selection', () => {
  const rawNodes = [
    { id: 'int:a', name: 'CalculateDaily', file: 'src/timesheet.go', start_line: 10, is_external: false, scope: 'internal', loc: 80 },
    { id: 'int:b', name: 'BuildRow', file: 'src/timesheet.go', start_line: 100, is_external: false, scope: 'internal', loc: 40 }
  ];
  const rawEdges = [];

  for (let i = 0; i < 24; i++) {
    const file = `src/caller_${i % 6}.go`;
    const id = `in:${i}`;
    rawNodes.push({ id, name: `TestCaller_${i}`, file, is_external: true, scope: 'external', loc: 20 });
    rawEdges.push({ source: id, target: i % 2 === 0 ? 'int:a' : 'int:b', direction: 'incoming', weight: 1 });
  }
  for (let i = 0; i < 15; i++) {
    const file = `src/callee_${i % 4}.go`;
    const id = `out:${i}`;
    rawNodes.push({ id, name: `Helper_${i}`, file, is_external: true, scope: 'external', loc: 25 });
    rawEdges.push({ source: 'int:a', target: id, direction: 'outgoing', weight: 2 });
  }

  const layout = layoutFunctionDrilldown('src/timesheet.go', rawNodes, rawEdges);
  assert.equal(layout.pods.useIncomingPods, true);
  assert.equal(layout.pods.useOutgoingPods, true);
  assert.equal(layout.pods.incomingPods.length, 6);
  assert.equal(layout.pods.outgoingPods.length, 4);

  // 3D Satellite Pods must not overlap each other
  const allPods3d = [...layout.pods.incomingPods, ...layout.pods.outgoingPods];
  for (let i = 0; i < allPods3d.length; i++) {
    for (let j = i + 1; j < allPods3d.length; j++) {
      const a = allPods3d[i], b = allPods3d[j];
      const d = Math.hypot(a.pos3d.x - b.pos3d.x, a.pos3d.y - b.pos3d.y, a.pos3d.z - b.pos3d.z);
      assert.ok(d >= a.podRadius3d + b.podRadius3d - 0.5, `3D pods ${a.id} & ${b.id} overlapped: ${d}`);
    }
  }

  const adjMap = buildAdjacencyMap(layout.edgeList);
  const overview = resolveDrilldownDisplay(layout, { adjMap });
  assert.equal(overview.items.filter(it => it.kind === 'pod').length, 10);
  assert.equal(overview.items.filter(it => it.kind === 'node').length, 2);

  // Expand one incoming pod and select an external member inside it without collapsing the pod
  const targetPod = layout.pods.incomingPods[0];
  const memberId = targetPod.members[0].id;
  assert.equal(findPodIdForNode(layout, memberId), targetPod.id);
  assert.equal(findPodIdForNode(layout, 'int:a'), null);

  const expanded = resolveDrilldownDisplay(layout, { expandedPodId: targetPod.id, selectedId: memberId, adjMap });
  assert.equal(expanded.items.filter(it => it.kind === 'pod').length, 9);
  assert.equal(expanded.items.filter(it => it.kind === 'node').length, 2 + targetPod.count);
  assert.ok(expanded.items.some(it => it.id === memberId));

  // Select internal node int:b (12 incoming, 0 outgoing -> reveals only its 12 direct callers)
  const isolated = resolveDrilldownDisplay(layout, { selectedId: 'int:b', adjMap });
  const visibleExternalNodes = isolated.items.filter(it => it.kind === 'node' && !it.n.isInternal);
  assert.equal(visibleExternalNodes.length, 12);
  assert.ok(POD_GROUP_THRESHOLD === 10);
});

test('dense all-files mode separates 2D clusters without overlap and fills 3D globes evenly', () => {
  const counts = [
    ['src/a.go', 96],
    ['src/b.go', 74],
    ['src/c.go', 52],
    ['src/d.go', 38],
    ['src/e.go', 24],
    ['src/f.go', 16]
  ];
  const rawNodes = [];
  const rawEdges = [];
  for (const [file, count] of counts) {
    const start = rawNodes.length;
    for (let i = 0; i < count; i++) {
      const id = `${file}:fn${i}`;
      rawNodes.push({ id, name: `fn${i}`, file, loc: 30 + i });
      if (i > 0) rawEdges.push({ source: id, target: rawNodes[start].id, direction: 'outgoing', weight: 1 });
    }
  }

  const { clusters, nodeMap } = layoutFunctionDrilldown('all', rawNodes, rawEdges);
  assert.equal(clusters.length, 6);

  for (let i = 0; i < clusters.length; i++) {
    for (let j = i + 1; j < clusters.length; j++) {
      const a = clusters[i], b = clusters[j];
      const dist = Math.hypot(a.center2d.x - b.center2d.x, a.center2d.y - b.center2d.y);
      assert.ok(dist >= a.radius2d + b.radius2d - 0.5, `2D clusters ${a.key} & ${b.key} overlapped`);
    }
    for (const id of clusters[i].memberIds) {
      const n = nodeMap.get(id);
      const d2 = Math.hypot(n.pos2d.x - clusters[i].center2d.x, n.pos2d.y - clusters[i].center2d.y);
      assert.ok(d2 <= clusters[i].radius2d, `Member ${id} escaped 2D circle`);
    }
  }

  const main = clusters[0];
  let core = 0, mid = 0, outer = 0;
  let minX = Infinity, maxX = -Infinity;
  let minY = Infinity, maxY = -Infinity;
  let minZ = Infinity, maxZ = -Infinity;
  for (const id of main.memberIds) {
    const n = nodeMap.get(id);
    const dx = n.pos3d.x - main.center3d.x;
    const dy = n.pos3d.y - main.center3d.y;
    const dz = n.pos3d.z - main.center3d.z;
    minX = Math.min(minX, dx); maxX = Math.max(maxX, dx);
    minY = Math.min(minY, dy); maxY = Math.max(maxY, dy);
    minZ = Math.min(minZ, dz); maxZ = Math.max(maxZ, dz);
    const ratio = Math.hypot(dx, dy, dz) / main.radius3d;
    if (ratio < 0.45) core++;
    else if (ratio < 0.78) mid++;
    else outer++;
  }
  const r = main.radius3d;
  assert.ok(core >= 5 && mid >= 16 && outer >= 26, `Expected uniform 3D fill, got core=${core} mid=${mid} outer=${outer}`);
  assert.ok(minX / r <= -0.70 && maxX / r >= 0.70, `Expected balanced 3D X span, got [${(minX / r).toFixed(2)}, ${(maxX / r).toFixed(2)}]`);
  assert.ok(minY / r <= -0.70 && maxY / r >= 0.70, `Expected balanced 3D Y span, got [${(minY / r).toFixed(2)}, ${(maxY / r).toFixed(2)}]`);
  assert.ok(minZ / r <= -0.70 && maxZ / r >= 0.70, `Expected balanced 3D Z span, got [${(minZ / r).toFixed(2)}, ${(maxZ / r).toFixed(2)}]`);
});
