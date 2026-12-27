// What the Plans page and the landing page's pricing show: the plans from smallest to largest with their
// limits as the server enforces them (GET /api/v3/plans), the words and prices of config/web/plans.json, and
// the design's MOCK parts (config/web/plans-mock.json): the Pro plan, marked `mock: true`, and the top-ups.
// A mock part steps aside for the real one: Pro once the server answers a level with that id, and
// everything mock once the file is gone.

const json = async (path) => {
  const response = await fetch(path);
  if (!response.ok) throw Object.assign(Error(path + ' answered ' + response.status), { status: response.status });
  return response.json();
};

/** {content, plans, credit}: credit is null when there are no top-ups to show. */
export async function loadPlans() {
  const [content, answer, mock] = await Promise.all([
    json('/config/web/plans.json'), json('/api/v3/plans'), json('/config/web/plans-mock.json').catch(() => ({})),
  ]);
  return arrangePlans(content, answer.plans, mock);
}

export function arrangePlans(content, offered, mock = {}) {
  const plans = offered.filter((plan) => content.plans[plan.id]).map((plan) => ({ ...content.plans[plan.id], ...plan }));
  if (mock.plan && !offered.some((plan) => plan.id === mock.plan.id)) plans.push({ ...mock.plan, mock: true });
  const rates = mock.credit?.rates || {};
  for (const plan of plans) if (rates[plan.id]) plan.credit = rates[plan.id];
  return { content, plans, credit: mock.credit && plans.every((plan) => plan.credit) ? mock.credit : null };
}
