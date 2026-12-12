import { useLayoutEffect, useRef, useState } from "react";

export function useInlineConfirmation() {
  const [confirming, setConfirming] = useState(false);
  const trigger = useRef<HTMLButtonElement>(null);
  const cancel = useRef<HTMLButtonElement>(null);
  const moveFocus = useRef(false);

  function open() {
    moveFocus.current = true;
    setConfirming(true);
  }

  function close(restoreFocus = true) {
    moveFocus.current = restoreFocus;
    setConfirming(false);
  }

  useLayoutEffect(() => {
    if (!moveFocus.current) return;
    moveFocus.current = false;
    (confirming ? cancel : trigger).current?.focus();
  }, [confirming]);

  return { confirming, trigger, cancel, open, close };
}
