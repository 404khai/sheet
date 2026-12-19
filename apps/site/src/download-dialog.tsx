import { useEffect, useRef, useState } from 'react'
import { CopyButton } from './copy-button'
import { getRelease, platforms, RELEASES, REPO, type Platform } from './download'
import { DownloadIcon, Icon } from './icons'
import { PlatformMark } from './marks'

function instructions(platform: Platform, file: string) {
  if (platform === 'macOS') {
    return 'Open the disk image and drag Sheet into Applications.'
  }
  if (platform === 'Windows') {
    return file.endsWith('.exe')
      ? 'Run the installer and follow the prompts. Windows may flag the unsigned installer.'
      : 'Extract the archive and open Sheet.exe. Windows may flag the unsigned app.'
  }
  return file.endsWith('.AppImage')
    ? 'Make the AppImage executable in its file properties, then open it to launch Sheet.'
    : 'Extract the archive and run Sheet/sheet. Requires Vulkan and Wayland or X11.'
}

function Command({ text, label }: { text: string; label: string }) {
  return (
    <div className="install-command">
      <code>{text}</code>
      <CopyButton text={text} label={label} />
    </div>
  )
}

function MacInstall() {
  return (
    <div className="mac-install">
      <details>
        <summary>
          Sheet isn’t notarized by Apple.
          <span>How to open <Icon name="down" /></span>
        </summary>
        <p>
          If you trust this download, try opening Sheet once. Then go to System Settings → Privacy &amp; Security
          and choose <a href="https://support.apple.com/en-us/102445">Open Anyway</a>.
        </p>
        <p>
          Or remove quarantine from Sheet in Terminal. Enter your Mac administrator password when prompted.
        </p>
        <Command text="sudo xattr -d com.apple.quarantine /Applications/Sheet.app" label="Copy quarantine command" />
      </details>
      <div className="install-divider">or install with Homebrew</div>
      <Command text="brew install --cask deepanshumishraa/tap/sheet" label="Copy Homebrew command" />
      <p className="brew-note">This cask removes quarantine from Sheet only.</p>
    </div>
  )
}

export function DownloadDialog({ initial, onClose }: { initial: Platform; onClose: () => void }) {
  const ref = useRef<HTMLDialogElement>(null)
  const [platform, setPlatform] = useState(initial)
  const [release, setRelease] = useState<Awaited<ReturnType<typeof getRelease>> | null>()
  const file = release?.file(platform)

  useEffect(() => {
    const dialog = ref.current
    if (!dialog || dialog.open) return
    dialog.showModal()
    getRelease().then(setRelease, () => setRelease(null))
  }, [])

  return (
    <dialog
      className="download-dialog"
      aria-labelledby="download-title"
      ref={ref}
      onClose={onClose}
      onClick={(event) => {
        if (event.target === event.currentTarget) ref.current?.close()
      }}
    >
      <div className="download-inner">
        <button className="icon-button close-dialog" aria-label="Close" onClick={() => ref.current?.close()}>
          <Icon name="close" />
        </button>
        <img src="/sheet.png" alt="" width="62" height="62" />
        <h2 id="download-title">Download Sheet</h2>
        <p>Free and open source. No account required.</p>
        <div className="platforms" role="group" aria-label="Operating system">
          {platforms.map((name) => (
            <button key={name} aria-pressed={platform === name} onClick={() => setPlatform(name)}>
              <PlatformMark target={name} />{name}
            </button>
          ))}
        </div>
        <div className="install" aria-live="polite">
          <h3>{platform} · {platform === 'macOS' ? 'Apple silicon' : 'x86-64'}</h3>
          <p>
            {release === undefined ? 'Checking the latest release…' : file
              ? instructions(platform, file)
              : 'Choose the latest available build for your system on GitHub.'}
          </p>
        </div>
        {release === undefined ? (
          <button className="button primary" disabled>Checking release…</button>
        ) : file && release ? (
          <a className="button primary" href={`${RELEASES}/download/${encodeURIComponent(release.version)}/${file}`}>
            <DownloadIcon /> Download {file.slice(file.indexOf('.'))}
          </a>
        ) : (
          <a className="button primary" href={`${RELEASES}/latest`}>Find downloads on GitHub <Icon name="external" /></a>
        )}
        {platform === 'macOS' && <MacInstall />}
        <p className="build-note">
          {release?.native === false && <>The editor shown here is newer than {release.version}. </>}
          {!release && release !== undefined && <>The native preview may be ahead of the latest release. </>}
          <a href={`${REPO}#run-from-source`}>Build from source <Icon name="external" /></a>
        </p>
      </div>
    </dialog>
  )
}
