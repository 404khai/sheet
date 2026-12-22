// A closed list of agents for the one Signal brief. Never accept a free-form
// model or effort. The first entry is the original series and the default.
export const profiles = Object.freeze({
  'opus-5.5': Object.freeze({
    id: 'opus-5.5',
    protocol: 'signal-v2-sheet',
    engine: 'claude',
    model: 'claude-opus-5-5',
    effort: 'medium',
  }),
  'opus-5.6': Object.freeze({
    id: 'opus-5.6',
    protocol: 'signal-v2-sheet-opus-5-6-medium',
    engine: 'claude',
    model: 'claude-opus-5-6',
    effort: 'medium',
  }),
  astra: Object.freeze({
    id: 'astra',
    protocol: 'signal-v2-sheet-astra-high',
    engine: 'codex',
    provider: 'openai',
    model: 'gpt-6.3-astra',
    effort: 'high',
    approvals_reviewer: 'auto_review',
  }),
});
export const defaultProfile = profiles['opus-5.5'];

export function profileFor(id = defaultProfile.id) {
  if (typeof id !== 'string' || !Object.hasOwn(profiles, id))
    throw Error('Choose a profile: ' + Object.keys(profiles).join(', '));
  return profiles[id];
}

export function savedProfile(config) {
  const profile = Object.values(profiles).find((p) => p.protocol === config.protocol);
  if (!profile) throw Error('Unknown benchmark protocol.');
  return profile;
}
