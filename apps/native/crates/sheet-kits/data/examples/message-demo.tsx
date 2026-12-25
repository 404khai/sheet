import { Avatar, AvatarFallback } from "@/registry/new-york-v4/ui/avatar"
import { Bubble, BubbleContent } from "@/registry/new-york-v4/ui/bubble"
import { Message, MessageAvatar, MessageContent, MessageHeader } from "@/registry/new-york-v4/ui/message"

export default function MessageDemo() {
  return (
    <Message className="w-80">
      <MessageAvatar><Avatar><AvatarFallback>MK</AvatarFallback></Avatar></MessageAvatar>
      <MessageContent>
        <MessageHeader>Maya</MessageHeader>
        <Bubble variant="muted"><BubbleContent>The new colours look great on mobile.</BubbleContent></Bubble>
      </MessageContent>
    </Message>
  )
}
