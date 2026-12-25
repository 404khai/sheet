import type { ReactNode } from 'react'
import type { Platform } from './download'
import claude from './marks/claude.svg?inline'
import codex from '../../native/apps/sheet/icons/agents/codex.svg?inline'
import grokBuild from '../../native/apps/sheet/icons/agents/grok-build.svg?inline'
import copilot from '../../native/apps/sheet/icons/agents/github-copilot.svg?inline'
import opencode from '../../native/apps/sheet/icons/agents/opencode.svg?inline'
import pi from '../../native/apps/sheet/icons/agents/color/pi.svg?inline'
import primeAgent from '../../native/apps/sheet/icons/agents/prime-agent.svg?inline'
import vscode from '../../native/apps/sheet/icons/agents/vscode.svg?inline'
import antigravity from '../../native/apps/sheet/icons/agents/color/antigravity.svg?inline'
import claudeColor from '../../native/apps/sheet/icons/agents/color/claude-code.svg?inline'
import codexColor from '../../native/apps/sheet/icons/agents/color/codex.svg?inline'
import vscodeColor from '../../native/apps/sheet/icons/agents/color/vscode.svg?inline'
import './marks.css'

/** The Apple mark, at its own tall aspect ratio. */
export function AppleMark() {
  return (
    <svg className="mark" viewBox="0 0 814 1000" aria-hidden="true">
      <path
        fill="currentColor"
        d="M788.1 340.9c-5.8 4.5-108.2 62.2-108.2 190.5 0 148.4 130.3 200.9 134.2 202.2-.6 3.2-20.7 71.9-68.7 141.9-42.8 61.6-87.5 123.1-155.5 123.1s-85.5-39.5-164-39.5c-76.5 0-103.7 40.8-165.9 40.8s-105.6-57-155.5-127C46.7 790.7 0 663 0 541.8c0-194.4 126.4-297.5 250.8-297.5 66.1 0 121.2 43.4 162.7 43.4 39.5 0 101.1-46 176.3-46 28.5 0 130.9 2.6 198.3 99.2zm-234-181.5c31.1-36.9 53.1-88.1 53.1-139.3 0-7.1-.6-14.3-1.9-20.1-50.6 1.9-110.8 33.7-147.1 75.8-28.5 32.4-55.1 83.6-55.1 135.5 0 7.8 1.3 15.6 1.9 18.1 3.2.6 8.4 1.3 13.6 1.3 45.4 0 102.5-30.4 135.5-71.3z"
      />
    </svg>
  )
}

export function WindowsMark() {
  return (
    <svg className="mark" viewBox="0 0 88 88" aria-hidden="true">
      <path
        fill="currentColor"
        d="M0 0h42v42H0zM46 0h42v42H46zM0 46h42v42H0zM46 46h42v42H46z"
      />
    </svg>
  )
}

/** A penguin silhouette for Linux, in the current text colour. */
export function LinuxMark() {
  return (
    <svg className="mark" viewBox="0 0 24 24" aria-hidden="true">
      <path
        fill="currentColor"
        d="M12.5 2C9.9 2 8.6 4.1 8.6 6.6c0 1.2-.3 2.1-1 3.2-1.1 1.7-2.6 3.8-2.6 6.2 0 1 .3 1.8.8 2.3-.3.7-.9 1.2-1.8 1.5-.6.2-.5.9.1 1.1 1.1.3 2.8.4 3.9-.4.7.3 1.5.5 2.5.5 1.2 0 2.2-.3 3-.7.9.6 2.3.6 3.6.3.6-.1.9-.7.4-1.1-.9-.6-1.3-1.2-1.4-1.9.9-.8 1.4-2 1.4-3.5 0-2.1-1.1-3.7-2.1-5.1-.8-1.1-1.3-2.1-1.3-3.4C15.9 4 14.9 2 12.5 2Zm-1.2 3.3c.5 0 .8.5.8 1.1s-.3 1.1-.8 1.1-.8-.5-.8-1.1.3-1.1.8-1.1Zm2.6 0c.5 0 .8.5.8 1.1s-.3 1.1-.8 1.1-.8-.5-.8-1.1.3-1.1.8-1.1ZM12.6 8c.8 0 1.5.5 1.5.9s-.9.9-1.5.9-1.5-.4-1.5-.9S11.8 8 12.6 8Z"
      />
    </svg>
  )
}

export function PlatformMark({ target }: { target: Platform }) {
  if (target === 'Windows') return <WindowsMark />
  if (target === 'Linux') return <LinuxMark />
  return <AppleMark />
}

const agents = {
  'VS Code': vscode,
  'GitHub Copilot': copilot,
  Codex: codex,
  'Claude Code': claude,
  'Grok Build': grokBuild,
  OpenCode: opencode,
  Antigravity: antigravity,
  Pi: pi,
  'Prime Agent': primeAgent,
}

export type Agent = keyof typeof agents

const presence = { ...agents, 'Claude Code': claudeColor, Codex: codexColor, 'VS Code': vscodeColor }

export function PresenceMark({ name }: { name: Agent }) {
  return <img data-agent={name} src={presence[name]} alt="" draggable={false} />
}

export function AppTile({ name, children }: { name: string; children: ReactNode }) {
  return (
    <span className="app-tile" data-app={name} aria-hidden="true">
      <span className="tile-face">{children}</span>
    </span>
  )
}

export function AgentMark({ name }: { name: Agent }) {
  return <AppTile name={name}><img className="agent-mark" src={agents[name]} alt="" draggable={false} /></AppTile>
}

export function GitHubMark() {
  return (
    <svg className="mark" aria-hidden="true" viewBox="0 0 24 24" fill="currentColor">
      <path d="M12 .297c-6.63 0-12 5.373-12 12 0 5.303 3.438 9.8 8.205 11.385.6.113.82-.258.82-.577 0-.285-.01-1.04-.015-2.04-3.338.724-4.042-1.61-4.042-1.61C4.422 18.07 3.633 17.7 3.633 17.7c-1.087-.744.084-.729.084-.729 1.205.084 1.838 1.236 1.838 1.236 1.07 1.835 2.809 1.305 3.495.998.108-.776.417-1.305.76-1.605-2.665-.3-5.466-1.332-5.466-5.93 0-1.31.465-2.38 1.235-3.22-.135-.303-.54-1.523.105-3.176 0 0 1.005-.322 3.3 1.23.96-.267 1.98-.399 3-.405 1.02.006 2.04.138 3 .405 2.28-1.552 3.285-1.23 3.285-1.23.645 1.653.24 2.873.12 3.176.765.84 1.23 1.91 1.23 3.22 0 4.61-2.805 5.625-5.475 5.92.42.36.81 1.096.81 2.22 0 1.606-.015 2.896-.015 3.286 0 .315.21.69.825.57C20.565 22.092 24 17.592 24 12.297c0-6.627-5.373-12-12-12" />
    </svg>
  )
}
