/**
 * Deterministic Hamilton (largest-remainder) integer apportionment matching the Rust core.
 * Never uses floating point for cent arithmetic.
 */
export interface FittedAllocation {
  categoryId: string;
  amountMinor: number;
}

export function fitBudgetPlanToPool(
  poolMinor: number,
  reserveMinor: number,
  eligibleIds: string[],
  weightsById: ReadonlyMap<string, number>,
): FittedAllocation[] {
  const ids: string[] = [];
  const seen = new Set<string>();
  for (const id of eligibleIds) {
    if (!seen.has(id)) {
      seen.add(id);
      ids.push(id);
    }
  }
  if (ids.length === 0) return [];

  const effectivePool = Number.isFinite(poolMinor) && poolMinor > 0 ? BigInt(Math.trunc(poolMinor)) : 0n;
  const rawReserve = reserveMinor > 0 && Number.isFinite(reserveMinor) ? BigInt(Math.trunc(reserveMinor)) : 0n;
  const effectiveReserve = rawReserve > effectivePool ? effectivePool : rawReserve;
  const allocatable = effectivePool - effectiveReserve;

  const weights = ids.map((id) => {
    const w = weightsById.get(id) ?? 0;
    return w > 0 && Number.isFinite(w) ? BigInt(Math.trunc(w)) : 0n;
  });
  const totalW = weights.reduce((a, b) => a + b, 0n);
  const n = BigInt(ids.length);

  const amounts = new Array<bigint>(ids.length).fill(0n);
  if (allocatable === 0n) {
    return ids.map((categoryId) => ({ categoryId, amountMinor: 0 }));
  }

  if (totalW === 0n) {
    const base = allocatable / n;
    const rem = Number(allocatable % n);
    for (let i = 0; i < ids.length; i += 1) {
      amounts[i] = base + (i < rem ? 1n : 0n);
    }
  } else {
    const remainders: Array<{ idx: number; rem: bigint }> = [];
    let floorSum = 0n;
    for (let i = 0; i < ids.length; i += 1) {
      const prod = weights[i] * allocatable;
      const floor = prod / totalW;
      floorSum += floor;
      amounts[i] = floor;
      remainders.push({ idx: i, rem: prod % totalW });
    }
    remainders.sort((a, b) => {
      if (a.rem !== b.rem) return a.rem > b.rem ? -1 : 1;
      const cmp = ids[a.idx].localeCompare(ids[b.idx]);
      if (cmp !== 0) return cmp;
      return a.idx - b.idx;
    });
    const leftover = Number(allocatable - floorSum);
    for (let i = 0; i < leftover && i < remainders.length; i += 1) {
      amounts[remainders[i].idx] += 1n;
    }
  }

  return ids.map((categoryId, i) => ({ categoryId, amountMinor: Number(amounts[i]) }));
}

