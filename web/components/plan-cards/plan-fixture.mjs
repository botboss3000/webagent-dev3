// What the tests of the Plans page and the landing page's pricing use for the server's answer and the two settings
// files: the UI-test container has no config/. plan-data.test.mjs compares it with the shipped files where they exist.

/** `GET /api/v3/plans`. */
export const LEVELS = [
  {
    "id": "free",
    "name": "Free",
    "limits": {
      "agents": 2,
      "storage_mb": 1024,
      "sessions": 10,
      "daily_turns": 300,
      "automations": 3,
      "code_hosts": false,
      "agent_users": 20,
      "agent_users_at_once": 3,
      "visitor_daily_turns": 30,
      "new_guests_per_agent_per_day": 10,
      "guest_retention_days": 30,
      "widgets": "trial",
      "widget_trial_days": 30,
      "runs_at_once": 2,
      "run_seconds": 1800,
      "run_steps": 100,
      "compute_seconds_per_day": 900
    }
  },
  {
    "id": "plus",
    "name": "Plus",
    "limits": {
      "agents": 10,
      "storage_mb": 20480,
      "sessions": 100,
      "daily_turns": null,
      "automations": 50,
      "code_hosts": true,
      "agent_users": 500,
      "agent_users_at_once": 9,
      "visitor_daily_turns": 100,
      "new_guests_per_agent_per_day": 200,
      "guest_retention_days": 365,
      "widgets": "yes",
      "widget_trial_days": null,
      "runs_at_once": 9,
      "run_seconds": 14400,
      "run_steps": 500,
      "compute_seconds_per_day": 18000
    }
  }
];

/** config/web/plans.json */
export const CONTENT = {
  "title": "Plans that grow with you.",
  "people": {
    "question": "How many people will chat each month?",
    "stops": [
      20,
      100,
      500,
      2000,
      5000
    ],
    "start": 1,
    "beyond": "Talk to us"
  },
  "plans": {
    "free": {
      "for": "Build an agent and try it on your site.",
      "price": {
        "month": 0
      },
      "models_cents": 0
    },
    "plus": {
      "for": "For a site with steady visitors and daily work.",
      "price": {
        "month": 20
      },
      "models_cents": 1500,
      "badge": "Most popular"
    }
  },
  "credit": {
    "title": "Top up any plan.",
    "lead": "Credit pays for model use past what your plan includes. Add $5, $20 or another amount up to $500. It doesn't expire.",
    "models": "Used first, before any credit. Models you connect with your own key use neither.",
    "amounts": [
      5,
      20
    ],
    "start": 1
  }
};

/** config/web/plans-mock.json */
export const MOCK = {
  "plan": {
    "id": "pro",
    "name": "Pro",
    "mark": "Proposed",
    "for": "Several locations or brands, with busy agents.",
    "price": {
      "month": 199,
      "year": 166
    },
    "yearly": "2 months free",
    "models_cents": 6000,
    "limits": {
      "agents": 30,
      "storage_mb": 102400,
      "sessions": 1000,
      "daily_turns": null,
      "automations": 200,
      "code_hosts": true,
      "agent_users": 5000,
      "agent_users_at_once": 20,
      "visitor_daily_turns": 300,
      "new_guests_per_agent_per_day": 1000,
      "guest_retention_days": 730,
      "widgets": "yes",
      "widget_trial_days": null,
      "runs_at_once": 25,
      "run_seconds": 43200,
      "run_steps": 2000,
      "compute_seconds_per_day": 72000
    }
  }
};

/** The JSON each address answers. */
export const ANSWERS = { '/api/v3/plans': { plans: LEVELS }, '/config/web/plans.json': CONTENT, '/config/web/plans-mock.json': MOCK };
