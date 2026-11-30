// Lines session B up on an order sent in both runs: its first occurrence in B
// is drawn where its first occurrence in A is. Only orders both sessions sent
// are offered.
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@hyperloopupv/frontend-kit/components";
import { useMemo } from "react";
import { sharedOrders } from "../../lib/comparator/align";
import { useStore } from "../../store/store";

export default function AlignOrderControl() {
  const ordersA = useStore((s) => s.orders);
  const ordersB = useStore((s) => s.comparedSession?.orders);
  const alignedOrder = useStore((s) => s.alignedOrder);
  const setAlignedOrder = useStore((s) => s.setAlignedOrder);
  const shared = useMemo(
    () => sharedOrders(ordersA, ordersB ?? []),
    [ordersA, ordersB],
  );

  return (
    <Select
      disabled={shared.length === 0}
      value={alignedOrder ?? ""}
      onValueChange={setAlignedOrder}
    >
      <SelectTrigger
        size="sm"
        className="h-7 max-w-[16rem] text-xs"
        aria-label="Align session B on an order"
      >
        <SelectValue
          placeholder={
            shared.length === 0 ? "No orders in common" : "Align on order"
          }
        />
      </SelectTrigger>
      <SelectContent>
        {shared.map((order) => (
          <SelectItem key={order.key} value={order.key}>
            {order.name} → {order.to}
          </SelectItem>
        ))}
      </SelectContent>
    </Select>
  );
}
