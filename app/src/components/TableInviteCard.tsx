"use client";
import { useState } from "react";
export function TableInviteCard({ tableId }: { tableId: number }) {
  const [copied, setCopied] = useState(false);
  const inviteUrl = typeof window === "undefined" ? `/table/${tableId}?join=1` : `${window.location.origin}/table/${tableId}?join=1`;
  const qrUrl = `https://api.qrserver.com/v1/create-qr-code/?size=160x160&data=${encodeURIComponent(inviteUrl)}`;
  async function copyInvite() { await navigator.clipboard?.writeText(inviteUrl); setCopied(true); window.setTimeout(() => setCopied(false), 1600); }
  return <div className="flex items-center gap-3 p-2 pixel-border-thin" aria-label="Table invite"><img src={qrUrl} alt={`QR code to join table ${tableId}`} width={72} height={72} /><div className="text-[8px] leading-relaxed"><div>INVITE TABLE #{tableId}</div><button type="button" className="pixel-btn pixel-btn-blue mt-2" onClick={() => void copyInvite()}>{copied ? "COPIED" : "COPY LINK"}</button></div></div>;
}