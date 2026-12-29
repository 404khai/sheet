import { useEffect, useRef, useState } from 'react'
import { getRelease, macChips, platforms, RELEASES, REPO, type MacChip, type Platform } from './download'
import { rich, t } from './i18n'
import { DownloadIcon, Icon } from './icons'
import { HomebrewInstall, InstallCommand } from './install-command'
import { playSound } from './sounds'
import { PlatformMark } from './marks'

function instructions(platform: Platform, file: string) {
  if (platform === 'macOS') {
    return t('Open the disk image and drag Sheet into Applications.')
  }
  if (platform === 'Windows') {
    return file.endsWith('.exe')
      ? t('Run the installer and follow the prompts. Windows may flag the unsigned installer.')
      : t('Extract the archive and open Sheet.exe. Windows may flag the unsigned app.')
  }
  return file.endsWith('.AppImage')
    ? t('Make the AppImage executable in its file properties, then open it to launch Sheet.')
    : t('Extract the archive and run Sheet/sheet. Requires Vulkan and Wayland or X11.')
}

function MacInstall() {
  return (
    <details className="mac-help" onToggle={event => playSound(event.currentTarget.open ? 'open' : 'close')}>
      <summary>{t('If macOS blocks Sheet')}</summary>
      <div className="mac-install">
        <p>
          {t('Sheet isn’t notarized by Apple. If macOS blocks Sheet and you trust this download, run this command in Terminal to remove quarantine.')}
        </p>
        <InstallCommand text="sudo xattr -d com.apple.quarantine /Applications/Sheet.app" label={t('Copy quarantine command')} />
        <p>
          {rich('Enter your administrator password if prompted. Or choose <a>Open Anyway</a> in System Settings → Privacy & Security.', {
            a: (text) => <a href="https://support.apple.com/en-us/102445">{text}</a>,
          })}
        </p>
      </div>
    </details>
  )
}

export function DownloadDialog({ initial, onClose }: { initial: Platform; onClose: () => void }) {
  const ref = useRef<HTMLDialogElement>(null)
  const [platform, setPlatform] = useState(initial)
  const [release, setRelease] = useState<Awaited<ReturnType<typeof getRelease>> | null>()
  const [chip, setChip] = useState<MacChip>('arm64')
  const file = release?.file(platform, chip)
  const noIntelBuild = platform === 'macOS' && chip === 'x64' && release && !file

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
        <button className="icon-button close-dialog" aria-label={t('Close')} onClick={() => ref.current?.close()}>
          <Icon name="close" />
        </button>
        <img src="/sheet.png?v=kit" alt="" width="62" height="62" />
        <h2 id="download-title">{t('Download Sheet')}</h2>
        <p>{t('Free and open source. No account required.')}</p>
        <div className="platforms" role="group" aria-label={t('Operating system')}>
          {platforms.map((name) => (
            <button key={name} data-ruido={platform === name ? undefined : 'select'} aria-pressed={platform === name} onClick={() => setPlatform(name)}>
              <PlatformMark target={name} />{name}
            </button>
          ))}
        </div>
        {platform === 'macOS' && (
          <div className="platforms chips" role="group" aria-label={t('Mac chip')}>
            {(Object.keys(macChips) as MacChip[]).map((name) => (
              <button key={name} data-ruido={chip === name ? undefined : 'select'} aria-pressed={chip === name} onClick={() => setChip(name)}>{t(macChips[name])}</button>
            ))}
          </div>
        )}
        <div className="install" aria-live="polite">
          <h3>{platform} · {platform === 'macOS' ? t(macChips[chip]) : 'x86-64'}</h3>
          <p>
            {release === undefined ? t('Checking the latest release…') : file
              ? instructions(platform, file)
              : noIntelBuild ? t('Sheet {0} has no Intel build. It arrives in the next release.', release.version) : t('Choose the latest available build for your system on GitHub.')}
          </p>
          {platform === 'macOS' && (
            <p className="chip-hint">{t('Not sure which Mac you have? Open Apple menu → About This Mac and look for Chip or Processor.')}</p>
          )}
        </div>
        {release === undefined ? (
          <button className="button primary" disabled>{t('Checking release…')}</button>
        ) : file && release ? (
          <a className="button primary" data-ruido="stamp" href={`${RELEASES}/download/${encodeURIComponent(release.version)}/${file}`}>
            <DownloadIcon /> {t('Download {0}', file.slice(file.indexOf('.')))}
          </a>
        ) : (
          <a className="button primary" data-ruido="stamp" href={`${RELEASES}/latest`}>{t('Find downloads on GitHub')} <Icon name="arrow" /></a>
        )}
        {platform === 'macOS' && (
          <div className="install-options">
            {chip === 'arm64' && <HomebrewInstall />}
            <MacInstall />
          </div>
        )}
        <p className="build-note">
          {release?.native === false && `${t('The editor shown here is newer than {0}.', release.version)} `}
          {!release && release !== undefined && `${t('The native preview may be ahead of the latest release.')} `}
          <a href={`${REPO}#run-from-source`}>{t('Build from source')} <Icon name="arrow" /></a>
        </p>
      </div>
    </dialog>
  )
}
