import { Command } from './code'
import { CopyButton } from './copy-button'
import { t } from './i18n'
import { playSound } from './sounds'

export function InstallCommand({ text, label }: { text: string; label: string }) {
  return (
    <div className="install-command">
      <Command text={text} />
      <CopyButton text={text} label={label} />
    </div>
  )
}

export function HomebrewInstall() {
  return (
    <details className="mac-help" onToggle={event => playSound(event.currentTarget.open ? 'open' : 'close')}>
      <summary>{t('Install with Homebrew')}</summary>
      <InstallCommand text="brew install --cask deepanshumishraa/tap/sheet" label={t('Copy Homebrew command')} />
    </details>
  )
}
