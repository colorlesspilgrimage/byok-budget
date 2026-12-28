import { ShieldAlert } from 'lucide-react';

export const SUBSCRIPTION_TOS_ACK_LABEL =
  "I understand my subscription's Terms of Service and accept full responsibility for using it with byok-budget.";

export function SubscriptionTosNotice({
  checkboxId,
  acknowledged,
  onAcknowledgedChange,
  compact = false,
}: {
  checkboxId: string;
  acknowledged: boolean;
  onAcknowledgedChange: (value: boolean) => void;
  compact?: boolean;
}) {
  return (
    <div
      data-testid="subscription-tos-notice"
      className={`rounded-xl border border-amber-300 bg-amber-50/90 text-amber-950 dark:border-amber-800 dark:bg-amber-950/30 dark:text-amber-100 ${
        compact ? 'p-3' : 'p-3.5'
      }`}
    >
      <div className="flex items-start gap-2.5">
        <ShieldAlert className="mt-0.5 h-4 w-4 shrink-0 text-amber-600 dark:text-amber-400" aria-hidden="true" />
        <div className="space-y-1.5 text-xs leading-relaxed">
          <p className="font-semibold">Subscription Terms of Service disclaimer</p>
          <p>
            Connecting a Claude or ChatGPT subscription login (in-app browser sign-in, pasted OAuth token, or local CLI import) is subject to your
            subscription provider&apos;s Terms of Service. You are solely responsible for reading, understanding, and
            complying with those terms.
          </p>
          <p>
            byok-budget is an independent project and is not affiliated with, endorsed by, or sponsored by Anthropic or
            OpenAI. <strong>byok-budget is not responsible or liable for any negative effects</strong> of using a
            subscription credential this way, including rate-limit changes, account restrictions, suspension, or
            termination.
          </p>
          <p>
            byok-budget stores tokens only in your OS secret store and rotates access tokens automatically using your
            refresh token. Signing in again in the browser, re-importing your CLI login, or saving a new token manually is always under your control.
          </p>
          <label htmlFor={checkboxId} className="flex cursor-pointer items-start gap-2 pt-1 font-medium">
            <input
              id={checkboxId}
              type="checkbox"
              checked={acknowledged}
              onChange={(e) => onAcknowledgedChange(e.target.checked)}
              className="mt-0.5 h-4 w-4 shrink-0 rounded border-amber-400 accent-amber-600"
            />
            <span>{SUBSCRIPTION_TOS_ACK_LABEL}</span>
          </label>
        </div>
      </div>
    </div>
  );
}
