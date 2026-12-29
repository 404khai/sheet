import figma from '../../native/apps/sheet/icons/figma.svg?inline'
import paper from '../../native/apps/sheet/icons/paper.svg?inline'

export const competitors = ['Figma', 'Paper'] as const
export type Competitor = typeof competitors[number]

const logos = { Sheet: '/sheet.png?v=kit', Figma: figma, Paper: paper }

export function Product({ name }: { name: keyof typeof logos }) {
  return (
    <span className="product-name">
      <img src={logos[name]} alt="" width="24" height="24" />{name}
    </span>
  )
}
