import { Bubble, BubbleContent } from "@/registry/new-york-v4/ui/bubble"
import { Message, MessageContent } from "@/registry/new-york-v4/ui/message"
import { MessageScroller, MessageScrollerContent, MessageScrollerItem, MessageScrollerProvider, MessageScrollerViewport } from "@/registry/new-york-v4/ui/message-scroller"

export default function MessageScrollerDemo() {
  return (
    <MessageScrollerProvider>
      <MessageScroller className="h-72 w-80 rounded-xl border">
        <MessageScrollerViewport className="p-4">
          <MessageScrollerContent className="gap-4">
            <MessageScrollerItem><Message><MessageContent><Bubble variant="muted"><BubbleContent>Can you review the checkout flow?</BubbleContent></Bubble></MessageContent></Message></MessageScrollerItem>
            <MessageScrollerItem><Message align="end"><MessageContent><Bubble align="end"><BubbleContent>On it. Two small notes so far.</BubbleContent></Bubble></MessageContent></Message></MessageScrollerItem>
            <MessageScrollerItem><Message><MessageContent><Bubble variant="muted"><BubbleContent>Perfect, send them here.</BubbleContent></Bubble></MessageContent></Message></MessageScrollerItem>
          </MessageScrollerContent>
        </MessageScrollerViewport>
      </MessageScroller>
    </MessageScrollerProvider>
  )
}
