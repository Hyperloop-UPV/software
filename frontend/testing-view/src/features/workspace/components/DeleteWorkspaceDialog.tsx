import {
  Button,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@hyperloopupv/frontend-kit";
import { DialogFooter } from "@hyperloopupv/frontend-kit/components/shadcn/dialog";

interface DeleteWorkspaceDialogProps {
  name: string;
  onConfirm: () => void;
  onClose: () => void;
}

/**
 * Asks before deleting a workspace. Not with `confirm()`, which stops the
 * window: what the others saved meanwhile would not arrive until after the
 * deletion, which would overwrite it.
 */
export const DeleteWorkspaceDialog = ({
  name,
  onConfirm,
  onClose,
}: DeleteWorkspaceDialogProps) => (
  <Dialog open onOpenChange={(open) => !open && onClose()}>
    {/* Enter and Space press its buttons, even if they have a binding */}
    <DialogContent className="sm:max-w-[425px]" data-key-bindings="off">
      <DialogHeader>
        <DialogTitle>{`Delete workspace "${name}"?`}</DialogTitle>
        <DialogDescription>
          Its charts, filters and key bindings are deleted too, in every window.
        </DialogDescription>
      </DialogHeader>
      <DialogFooter>
        <Button variant="ghost" onClick={onClose}>
          Cancel
        </Button>
        <Button
          variant="destructive"
          onClick={() => {
            onConfirm();
            onClose();
          }}
        >
          Delete
        </Button>
      </DialogFooter>
    </DialogContent>
  </Dialog>
);
