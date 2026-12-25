import { FileTextIcon, XIcon } from "lucide-react"
import { Attachment, AttachmentAction, AttachmentActions, AttachmentContent, AttachmentDescription, AttachmentMedia, AttachmentTitle } from "@/registry/new-york-v4/ui/attachment"

export default function AttachmentDemo() {
  return (
    <Attachment className="w-72">
      <AttachmentMedia><FileTextIcon /></AttachmentMedia>
      <AttachmentContent>
        <AttachmentTitle>launch-plan.pdf</AttachmentTitle>
        <AttachmentDescription>PDF · 2.4 MB</AttachmentDescription>
      </AttachmentContent>
      <AttachmentActions>
        <AttachmentAction aria-label="Remove"><XIcon /></AttachmentAction>
      </AttachmentActions>
    </Attachment>
  )
}
