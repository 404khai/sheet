import { CalendarIcon, HomeIcon, InboxIcon, SearchIcon, SettingsIcon } from "lucide-react"
import { Sidebar, SidebarContent, SidebarFooter, SidebarGroup, SidebarGroupContent, SidebarGroupLabel, SidebarHeader, SidebarMenu, SidebarMenuButton, SidebarMenuItem, SidebarProvider } from "@/registry/new-york-v4/ui/sidebar"

const items = [["Home", HomeIcon], ["Inbox", InboxIcon], ["Calendar", CalendarIcon], ["Search", SearchIcon]]

export default function SidebarDemo() {
  return (
    <SidebarProvider className="min-h-0 w-64">
      <Sidebar collapsible="none" className="h-96 w-64 rounded-lg border">
        <SidebarHeader className="px-4 pt-4 text-sm font-semibold">Acme Inc</SidebarHeader>
        <SidebarContent>
          <SidebarGroup>
            <SidebarGroupLabel>Workspace</SidebarGroupLabel>
            <SidebarGroupContent>
              <SidebarMenu>
                {items.map(([title, Icon], i) => (
                  <SidebarMenuItem key={title}>
                    <SidebarMenuButton isActive={i === 0}><Icon /><span>{title}</span></SidebarMenuButton>
                  </SidebarMenuItem>
                ))}
              </SidebarMenu>
            </SidebarGroupContent>
          </SidebarGroup>
        </SidebarContent>
        <SidebarFooter>
          <SidebarMenu><SidebarMenuItem><SidebarMenuButton><SettingsIcon /><span>Settings</span></SidebarMenuButton></SidebarMenuItem></SidebarMenu>
        </SidebarFooter>
      </Sidebar>
    </SidebarProvider>
  )
}
