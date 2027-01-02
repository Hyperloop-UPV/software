import { SettingsPanel } from "../components/settings/SettingsPanel";
import { useAdjBoards } from "../hooks/useAdjBoards";

/** The mode selector adds to the URL the ADJ branch picked in it. */
const branch =
  new URLSearchParams(window.location.search).get("branch") ?? undefined;

/** The settings as a whole window, which the mode selector opens. */
export const SettingsWindow = () => {
  const boards = useAdjBoards({ branch });

  return (
    <main className="bg-background text-foreground flex h-full flex-col gap-4 p-6">
      <SettingsPanel
        title={
          <h1 className="text-lg leading-none font-semibold">
            System Configuration
          </h1>
        }
        savingNote="The next view you open starts with what you save here."
        boards={boards}
        onClose={() => window.close()}
      />
    </main>
  );
};
