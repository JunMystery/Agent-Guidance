import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import {
  buildCommunityMap,
  resolveCommunityKey,
  layoutSymbolBundling
} from '../../js/render/graphLayout.js';

describe('Symbol Graph Radial Edge Bundling Layout', () => {
  it('handles empty input safely', () => {
    const res = layoutSymbolBundling([], [], []);
    assert.equal(res.nodeArr.length, 0);
    assert.equal(res.edgeList.length, 0);
    assert.equal(res.arcs.length, 0);
    assert.equal(Number.isFinite(res.ringR), true);
  });

  it('maps Leiden communities, drops self-loops, clamps bad loc, and sorts connected before orphans', () => {
    const nodes = [
      { id: 'orph1', label: 'orph1', kind: 'function', file: 'src/dashboard/a.rs', loc: -20 },
      { id: 'fn_b', label: 'fn_b', kind: 'function', file: 'src/dashboard/b.rs', loc: 80 },
      { id: 'fn_a', label: 'fn_a', kind: 'struct', file: 'src/dashboard/a.rs', loc: Number.NaN },
      { id: 'ctx_1', label: 'ctx_1', kind: 'module', file: 'src/context/engine.rs', loc: 150 }
    ];
    const edges = [
      { source: 'fn_a', target: 'fn_b', type: 'calls', origin: 'ast' },
      { source: 'fn_a', target: 'fn_a', type: 'calls', origin: 'ast' },
      { source: 'fn_b', target: 'ctx_1', type: 'semantic', origin: 'semantic', dashed: true },
      { source: 'fn_b', target: 'missing_node', type: 'calls', origin: 'ast' }
    ];
    const communities = [
      { id: 'c1', level: 'MacroSubsystem', summary: { title: 'Dashboard' }, member_files: ['src/dashboard/a.rs', 'src/dashboard/b.rs'] }
    ];

    const res = layoutSymbolBundling(nodes, edges, communities);
    assert.equal(res.nodeArr.length, 4);
    assert.equal(res.connectedCount, 3);
    assert.equal(res.orphanCount, 1);

    // Excludes self-loop (fn_a -> fn_a) and dangling edge, keeps semantic link
    assert.equal(res.edgeList.length, 2);
    assert.equal(res.nodeMap.get('fn_a').deg, 1);
    const semEdge = res.edgeList.find(e => e.target === 'ctx_1');
    assert.equal(semEdge.origin, 'semantic');
    assert.equal(semEdge.dashed, true);
    assert.ok(res.commColorMap instanceof Map);
    assert.equal(res.commColorMap.get('Dashboard'), res.arcs.find(a => a.key === 'Dashboard').color);

    const dashArc = res.arcs.find(a => a.key === 'Dashboard');
    assert.ok(dashArc, 'Expected Leiden Dashboard arc');
    assert.equal(dashArc.members.length, 3);
    // Connected nodes sorted before orphan within the arc
    assert.equal(dashArc.members[2].id, 'orph1');
    assert.equal(dashArc.members[0].id, 'fn_a');

    for (const n of res.nodeArr) {
      assert.ok(Number.isFinite(n.x) && Number.isFinite(n.y));
      assert.ok(Number.isFinite(n.bundleX) && Number.isFinite(n.bundleY));
      assert.ok(n.barLen >= 3 && n.barLen <= 15);
      assert.ok(n.outerArcR > n.ringR);
    }
  });

  it('caps arcs at maxCommunities and merges overflow into trailing other arc', () => {
    const nodes = [
      // Pre-existing large 'other' community among top groups
      ...Array.from({ length: 4 }, (_, i) => ({ id: `other_${i}`, label: `other_${i}`, file: `other/f${i}.rs`, loc: 20 })),
      ...Array.from({ length: 14 }, (_, i) => ({ id: `n_${i}`, label: `n_${i}`, file: `mod_${i}/file.rs`, loc: 20 + i }))
    ];
    const edges = nodes.slice(0, -1).map((n, i) => ({
      source: n.id,
      target: nodes[i + 1].id,
      type: 'calls'
    }));

    const res = layoutSymbolBundling(nodes, edges, [], { maxCommunities: 12 });
    assert.equal(res.arcs.length, 12);
    assert.equal(res.arcs[res.arcs.length - 1].key, 'other');
    assert.equal(res.arcs[res.arcs.length - 1].members.length, 7);
  });

  it('excludes orphans when hideOrphans is true', () => {
    const nodes = [
      { id: 'a', label: 'a', file: 'core/a.rs', loc: 30 },
      { id: 'b', label: 'b', file: 'core/b.rs', loc: 50 },
      { id: 'c', label: 'c', file: 'core/c.rs', loc: 10 }
    ];
    const edges = [{ source: 'a', target: 'b', type: 'calls' }];

    const res = layoutSymbolBundling(nodes, edges, [], { hideOrphans: true });
    assert.equal(res.nodeArr.length, 2);
    assert.equal(res.nodeMap.has('c'), false);
    assert.equal(res.orphanCount, 1);
  });

  it('normalizes Windows backslash paths when resolving communities', () => {
    const commMap = buildCommunityMap([
      { id: 'g1', summary: { title: 'Gate' }, member_files: ['src\\gate\\entry.rs'] }
    ]);
    assert.equal(resolveCommunityKey({ id: 'x', file: 'src/gate/entry.rs' }, commMap), 'Gate');
    assert.equal(resolveCommunityKey({ id: 'y', file: '' }, commMap), 'core');
  });
});
