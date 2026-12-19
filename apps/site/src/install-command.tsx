import { CopyButton } from './copy-button'
import { detectPlatform } from './download'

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
      <div className="brew-row">
        <span>or</span>
        <InstallCommand text="brew install --cask deepanshumishraa/tap/sheet" label="Copy Homebrew command" />
      </div>
      <small>Apple silicon Macs · Removes quarantine from Sheet.app only</small>
    </div>
  )
}
