// Radial Edge Bundling layout engine for Symbol Graph.
import { computeHubThreshold } from './graphLabels.js';
import { buildAdjacencyMap } from './graph3dEngine.js';

export const COMM_COLORS = [
  '#00e5ff', '#ec4899', '#10b981', '#a78bfa',
  '#f59e0b', '#38bdf8', '#fb7185', '#34d399',
  '#22d3ee', '#c084fc', '#f97316', '#4ade80'
];

export function buildCommunityMap(rawCommunities) {
  const commMap = new Map();
  const commList = Array.isArray(rawCommunities) ? rawCommunities : (rawCommunities?.communities || []);
  const macro = commList.filter(c => c.level === 'MacroSubsystem' || c.level === 0 || !c.level);
  const chosen = macro.length ? macro : commList;
  for (const c of chosen) {
    const title = c.summary?.title || c.id;
    if (!title) continue;
    const entities = c.member_entity_ids || c.entity_ids || [];
    const files = c.member_files || c.file_paths || [];
    for (const eid of entities) commMap.set(eid, title);
    for (const fp of files) {
      commMap.set(fp, title);
      commMap.set(String(fp).replace(/\\/g, '/'), title);
    }
  }
  return commMap;
}

export function resolveCommunityKey(node, commMap) {
  const cleanFile = node.file ? String(node.file).replace(/\\/g, '/') : '';
  const mapped = commMap.get(node.id) || commMap.get(node.file) || commMap.get(cleanFile);
  if (mapped) return mapped;
  const parts = cleanFile.split('/').filter(Boolean);
  if (parts[0] === 'src' && parts.length > 2) return `${parts[0]}/${parts[1]}`;
  if (parts.length > 0 && parts[0]) return parts[0];
  return 'core';
}

function normalizeAndScoreNodes(slicedNodes, rawEdges, commMap) {
  const idSet = new Set(slicedNodes.map(n => n.id));
  const validEdges = rawEdges.filter(e => e.source !== e.target && idSet.has(e.source) && idSet.has(e.target));
  const inDeg = new Map();
  const outDeg = new Map();
  for (const e of validEdges) {
    outDeg.set(e.source, (outDeg.get(e.source) || 0) + 1);
    inDeg.set(e.target, (inDeg.get(e.target) || 0) + 1);
  }
  const enriched = slicedNodes.map(n => {
    const inC = inDeg.get(n.id) || 0;
    const outC = outDeg.get(n.id) || 0;
    const deg = inC + outC;
    return {
      ...n,
      inDeg: inC,
      outDeg: outC,
      deg,
      isOrphan: deg === 0,
      isHub: false,
      commKey: resolveCommunityKey(n, commMap)
    };
  });
  const hubThreshold = computeHubThreshold(enriched);
  for (const n of enriched) n.isHub = n.deg >= hubThreshold;
  return { enriched, validEdges, hubThreshold };
}

function groupAndCapCommunities(visible, maxCommunities) {
  const buckets = new Map();
  for (const n of visible) {
    if (!buckets.has(n.commKey)) buckets.set(n.commKey, []);
    buckets.get(n.commKey).push(n);
  }
  const entries = Array.from(buckets.entries()).sort((a, b) => b[1].length - a[1].length);
  if (entries.length > maxCommunities) {
    const nonOther = entries.filter(([k]) => k !== 'other');
    const existingOther = entries.find(([k]) => k === 'other');
    const head = nonOther.slice(0, maxCommunities - 1);
    const tailItems = existingOther ? [...existingOther[1]] : [];
    for (const [, list] of nonOther.slice(maxCommunities - 1)) {
      for (const item of list) {
        item.commKey = 'other';
        tailItems.push(item);
      }
    }
    head.push(['other', tailItems]);
    return head;
  }
  return entries;
}

function sortGroupMembers(members) {
  return members.sort((a, b) => {
    if (a.isOrphan !== b.isOrphan) return Number(a.isOrphan) - Number(b.isOrphan);
    const fa = String(a.file || '').replace(/\\/g, '/');
    const fb = String(b.file || '').replace(/\\/g, '/');
    if (fa !== fb) return fa.localeCompare(fb);
    if (a.deg !== b.deg) return b.deg - a.deg;
    return String(a.label || a.id).localeCompare(String(b.label || b.id));
  });
}

function computeArcSpans(groups, visibleCount) {
  const commCount = groups.length;
  if (commCount === 0) return [];
  const gap = commCount <= 1 ? 0.08 : Math.min(0.14, 0.75 / commCount);
  const totalSpan = Math.max(0.5, Math.PI * 2 - gap * commCount);
  const minSpan = Math.min(0.16, totalSpan / (commCount * 2));
  const rawSpans = groups.map(([, list]) => Math.max(minSpan, (list.length / Math.max(visibleCount, 1)) * totalSpan));
  const rawSum = rawSpans.reduce((s, v) => s + v, 0) || 1;
  const scaleFactor = totalSpan / rawSum;

  let cursor = -Math.PI / 2 + gap / 2;
  return groups.map(([key, members], idx) => {
    const span = rawSpans[idx] * scaleFactor;
    const startAngle = cursor;
    const endAngle = cursor + span;
    cursor = endAngle + gap;
    return {
      key,
      name: key,
      count: members.length,
      members,
      startAngle,
      endAngle,
      midAngle: (startAngle + endAngle) / 2,
      span,
      color: COMM_COLORS[idx % COMM_COLORS.length]
    };
  });
}

export function layoutSymbolBundling(rawNodes = [], rawEdges = [], rawCommunities = [], opts = {}) {
  const maxNodes = opts.maxNodes ?? 300;
  const maxCommunities = opts.maxCommunities ?? 12;
  const hideOrphans = Boolean(opts.hideOrphans);

  const sliced = rawNodes.slice(0, maxNodes);
  const commMap = buildCommunityMap(rawCommunities);
  const { enriched, validEdges, hubThreshold } = normalizeAndScoreNodes(sliced, rawEdges, commMap);

  const connectedCount = enriched.filter(n => !n.isOrphan).length;
  const orphanCount = enriched.length - connectedCount;
  const visible = hideOrphans ? enriched.filter(n => !n.isOrphan) : enriched;

  const groups = groupAndCapCommunities(visible, maxCommunities);
  const ringR = visible.length === 0 ? 180 : Math.max(190, Math.min(340, 140 + visible.length * 0.72));
  const outerArcR = ringR + 30;
  const labelArcR = outerArcR + 18;
  const maxLoc = Math.max(1, ...visible.map(n => Math.max(0, Number(n.loc) || 0)));

  const arcs = computeArcSpans(groups, visible.length).map(arc => ({
    ...arc,
    radius: outerArcR,
    labelRadius: labelArcR
  }));
  const commColorMap = new Map(arcs.map(a => [a.key, a.color]));

  const nodeMap = new Map();
  for (const arc of arcs) {
    sortGroupMembers(arc.members);
    const len = arc.members.length;
    arc.members.forEach((n, idx) => {
      const angle = arc.startAngle + ((idx + 0.5) / len) * arc.span;
      const cos = Math.cos(angle);
      const sin = Math.sin(angle);
      const radius = n.isOrphan ? 3.0 : Math.max(3.4, Math.min(8.5, 3.4 + Math.sqrt(n.deg) * 1.15));
      const safeLoc = Math.max(0, Number(n.loc) || 0);
      const barLen = 3 + Math.min(12, (safeLoc / maxLoc) * 12);
      const bundleX = (cos * ringR * 0.36 + Math.cos(arc.midAngle) * ringR * 0.28) * 0.5;
      const bundleY = (sin * ringR * 0.36 + Math.sin(arc.midAngle) * ringR * 0.28) * 0.5;
      nodeMap.set(n.id, {
        ...n,
        x: cos * ringR,
        y: sin * ringR,
        ringR,
        outerArcR,
        angle,
        radius,
        barLen,
        bundleX,
        bundleY,
        color: arc.color,
        commColor: arc.color
      });
    });
  }

  const nodeArr = Array.from(nodeMap.values());
  const edgeList = validEdges
    .filter(e => nodeMap.has(e.source) && nodeMap.has(e.target))
    .map((e, idx) => ({ ...e, offset: (idx * 0.6180339887) % 1 }));
  const adjMap = buildAdjacencyMap(edgeList);

  return {
    nodeMap,
    nodeArr,
    edgeList,
    adjMap,
    arcs,
    commColorMap,
    ringR,
    outerArcR,
    labelArcR,
    connectedCount,
    orphanCount,
    hubThreshold
  };
}
