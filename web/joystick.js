// Clockwise octants starting at Right, using the same digital bits as the D-pad.
const masks = [8, 10, 2, 6, 4, 5, 1, 9];

export function stickMask(x, y, previous) {
  // Distances in CSS pixels. Engage at 12px, release inside 8px.
  if (Math.hypot(x, y) < (previous ? 8 : 12)) return 0;
  const octant = (Math.atan2(y, x) * 4 / Math.PI + 8) % 8;
  const delta = Math.abs(octant - masks.indexOf(previous));
  // Retain the held direction for an extra 1/8 octant across either boundary.
  if (previous && Math.min(delta, 8 - delta) <= .625) return previous;
  return masks[Math.round(octant) % 8];
}
