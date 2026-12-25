import { Bubble, BubbleContent } from "@/registry/new-york-v4/ui/bubble"

export default function BubbleDemo() {
  return (
    <div className="flex w-80 flex-col gap-2">
      <Bubble variant="muted"><BubbleContent>Is the new homepage ready to share?</BubbleContent></Bubble>
      <Bubble align="end"><BubbleContent>Almost. Sending it over this afternoon.</BubbleContent></Bubble>
    </div>
  )
}
