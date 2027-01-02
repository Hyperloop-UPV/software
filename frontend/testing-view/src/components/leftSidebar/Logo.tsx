import { SidebarMenuButton } from "@hyperloopupv/frontend-kit";
import { Link } from "react-router";
import logo from "@hyperloopupv/frontend-kit/outreach/main/logo_icon.svg";
import softwareLogo from "@hyperloopupv/frontend-kit/outreach/main/software_black.png";

/** The team's icon and the Software logo. Collapsed, only the icon fits. */
const Logo = () => {
  return (
    <Link to="/">
      <SidebarMenuButton
        size="lg"
        tooltip="Hyperloop UPV — Testing View"
        className="gap-2.5 text-base font-bold"
      >
        {/* The icon fills only the middle half of its file */}
        <span className="size-8 shrink-0 overflow-hidden">
          <img
            src={logo}
            alt="Hyperloop UPV"
            className="size-full scale-[2.045] dark:invert"
          />
        </span>
        <span
          className="bg-sidebar-border h-6 w-px shrink-0 group-data-[collapsible=icon]:hidden"
          aria-hidden
        />
        <img
          src={softwareLogo}
          alt="Software"
          className="h-7 w-auto shrink-0 group-data-[collapsible=icon]:hidden dark:invert"
        />
        <span>Testing View</span>
      </SidebarMenuButton>
    </Link>
  );
};

export default Logo;
