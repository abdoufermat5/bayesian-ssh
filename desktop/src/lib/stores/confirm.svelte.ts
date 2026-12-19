type ConfirmRequest = {
  title: string;
  body: string;
  confirmLabel: string;
  resolve: (ok: boolean) => void;
};

let pending = $state<ConfirmRequest | null>(null);

export function pendingConfirm(): ConfirmRequest | null {
  return pending;
}

export function confirmAction(title: string, body: string, confirmLabel = "Continue"): Promise<boolean> {
  return new Promise((resolve) => {
    pending = { title, body, confirmLabel, resolve };
  });
}

export function settleConfirm(ok: boolean) {
  const current = pending;
  pending = null;
  current?.resolve(ok);
}
