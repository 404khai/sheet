import alignCenter from '../../native/apps/sheet/icons/glyphwork/solid/align-center.svg?inline'
import alignLeft from '../../native/apps/sheet/icons/glyphwork/solid/align-left.svg?inline'
import alignRight from '../../native/apps/sheet/icons/glyphwork/solid/align-right.svg?inline'
import alignStart from '../../native/apps/sheet/icons/glyphwork/solid/align-start.svg?inline'
import alignHorizontal from '../../native/apps/sheet/icons/glyphwork/solid/align-horizontal-center.svg?inline'
import alignEnd from '../../native/apps/sheet/icons/glyphwork/solid/align-end.svg?inline'
import alignTop from '../../native/apps/sheet/icons/glyphwork/solid/align-top.svg?inline'
import alignVertical from '../../native/apps/sheet/icons/glyphwork/solid/align-vertical-center.svg?inline'
import alignBottom from '../../native/apps/sheet/icons/glyphwork/solid/align-bottom.svg?inline'
import arrow from '../../native/apps/sheet/icons/glyphwork/solid/arrow-right.svg?inline'
import agent from '../../native/apps/sheet/icons/glyphwork/solid/bot.svg?inline'
import branch from '../../native/apps/sheet/icons/glyphwork/solid/git-branch.svg?inline'
import atom from '../../native/apps/sheet/icons/glyphwork/solid/atom.svg?inline'
import link from '../../native/apps/sheet/icons/glyphwork/solid/link.svg?inline'
import split from '../../native/apps/sheet/icons/glyphwork/solid/split-diff.svg?inline'
import book from '../../native/apps/sheet/icons/glyphwork/solid/book-open.svg?inline'
import check from '../../native/apps/sheet/icons/glyphwork/solid/check.svg?inline'
import down from '../../native/apps/sheet/icons/glyphwork/solid/chevron-down.svg?inline'
import next from '../../native/apps/sheet/icons/glyphwork/solid/chevron-right.svg?inline'
import code from '../../native/apps/sheet/icons/glyphwork/solid/code-xml.svg?inline'
import component from '../../native/apps/sheet/icons/glyphwork/solid/component.svg?inline'
import copy from '../../native/apps/sheet/icons/glyphwork/solid/copy.svg?inline'
import corner from '../../native/apps/sheet/icons/glyphwork/solid/corner-radius.svg?inline'
import cursor from '../../native/apps/sheet/icons/glyphwork/solid/cursor.svg?inline'
import file from '../../native/apps/sheet/icons/glyphwork/solid/file.svg?inline'
import frame from '../../native/apps/sheet/icons/glyphwork/solid/frame.svg?inline'
import globe from '../../native/apps/sheet/icons/glyphwork/solid/globe.svg?inline'
import group from '../../native/apps/sheet/icons/glyphwork/solid/group.svg?inline'
import hand from '../../native/apps/sheet/icons/glyphwork/solid/hand.svg?inline'
import hash from '../../native/apps/sheet/icons/glyphwork/solid/hash.svg?inline'
import history from '../../native/apps/sheet/icons/glyphwork/solid/history.svg?inline'
import home from '../../native/apps/sheet/icons/glyphwork/solid/house.svg?inline'
import image from '../../native/apps/sheet/icons/glyphwork/solid/image.svg?inline'
import images from '../../native/apps/sheet/icons/glyphwork/solid/images.svg?inline'
import info from '../../native/apps/sheet/icons/glyphwork/solid/info-circle.svg?inline'
import layers from '../../native/apps/sheet/icons/glyphwork/solid/layers.svg?inline'
import comment from '../../native/apps/sheet/icons/glyphwork/solid/message-square.svg?inline'
import minus from '../../native/apps/sheet/icons/glyphwork/solid/minus.svg?inline'
import moon from '../../native/apps/sheet/icons/glyphwork/solid/moon.svg?inline'
import pen from '../../native/apps/sheet/icons/glyphwork/solid/pen-nib.svg?inline'
import play from '../../native/apps/sheet/icons/glyphwork/solid/play.svg?inline'
import plus from '../../native/apps/sheet/icons/glyphwork/solid/plus.svg?inline'
import reset from '../../native/apps/sheet/icons/glyphwork/solid/rotate-ccw.svg?inline'
import rotate from '../../native/apps/sheet/icons/glyphwork/solid/rotate-cw.svg?inline'
import search from '../../native/apps/sheet/icons/glyphwork/solid/magnifier.svg?inline'
import shapes from '../../native/apps/sheet/icons/glyphwork/solid/shapes.svg?inline'
import sidebar from '../../native/apps/sheet/icons/glyphwork/solid/sidebar.svg?inline'
import sliders from '../../native/apps/sheet/icons/glyphwork/solid/sliders-horizontal.svg?inline'
import sparkles from '../../native/apps/sheet/icons/glyphwork/solid/sparkles.svg?inline'
import square from '../../native/apps/sheet/icons/glyphwork/solid/square.svg?inline'
import stop from '../../native/apps/sheet/icons/glyphwork/solid/stop.svg?inline'
import sun from '../../native/apps/sheet/icons/glyphwork/solid/sun.svg?inline'
import type from '../../native/apps/sheet/icons/glyphwork/solid/type.svg?inline'
import close from '../../native/apps/sheet/icons/glyphwork/solid/x.svg?inline'

const icons = {
  alignStart, alignHorizontal, alignEnd, alignTop, alignVertical, alignBottom, info, rotate, search, sliders,
  agent, alignCenter, alignLeft, alignRight, arrow, branch, atom, link, split, book, check, down, next, code, component,
  copy, corner, cursor, file, frame, globe, group, hand, hash, history, home, image, images, layers, comment,
  minus, moon, pen, play, plus, reset, shapes, sidebar, sparkles, square, stop, sun, type, close,
}

export type IconName = keyof typeof icons

export function Icon({ name }: { name: IconName }) {
  return <span className="glyph" aria-hidden="true" style={{ maskImage: `url("${icons[name]}")` }} />
}

export function DownloadIcon() {
  return (
    <svg className="mark" viewBox="0 0 20 20" fill="none" stroke="currentColor" strokeWidth="1.75" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
      <path d="M10 2.5v10m-4-4 4 4 4-4M3 13v2a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2v-2" />
    </svg>
  )
}
