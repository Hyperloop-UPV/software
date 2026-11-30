// Comparator mode sets two logging sessions against each other: session A is
// the one open in the sidebar, session B is opened on this page.
import { GitCompare } from "@hyperloopupv/frontend-kit/icons";
import EmptyView from "../components/EmptyView";
import RecentSessions from "../components/sidebar/RecentSessions";
import { useStore } from "../store/store";

export default function ComparatorPage() {
  const folderName = useStore((s) => s.folderName);
  if (!folderName) {
    return (
      <EmptyView
        icon={GitCompare}
        title="Open a logging session"
        description="Load session A from the left sidebar, then open a second session here to compare them."
      >
        <RecentSessions />
      </EmptyView>
    );
  }
  return (
    <EmptyView
      icon={GitCompare}
      title="Open a session to compare"
      description={`Session A is ${folderName}. Open session B to compare its measurements against it.`}
    />
  );
}
