import { CopyButton } from './copy-button'
import { detectPlatform } from './download'
import { t } from './i18n'

export function InstallCommand({ text, label }: { text: string; label: string }) {
  return (
    <div className="install-command">
      <code>{text}</code>
      <CopyButton text={text} label={label} />
    </div>
  )
}

export function HomebrewInstall() {
  const platform = detectPlatform()
  if (platform === 'Windows' || platform === 'Linux') return null

  return (
    <div className="brew-install">
      <span className="brew-divider">{t('or')}</span>
      <InstallCommand text="brew install --cask deepanshumishraa/tap/sheet" label={t('Copy Homebrew command')} />
    </div>
  )
}
