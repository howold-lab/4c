import { useCallback, useState } from "react";
import { useTranslation } from "react-i18next";
import { readFrameProof } from "../../features/connect/protocol";
import type { MessageLinkPreview as Preview } from "../../utils/messageLinkPreview";
import { GraphicViewer } from "../viewer/GraphicViewer";
import { dialogIconKey } from "../ui/toolbarKey";
import { WorkspaceMediaPreview } from "../workspace/WorkspaceMediaPreview";
import { DocumentPreview } from "./DocumentPreview";
import { MediaLightbox } from "./MediaLightbox";
import { pauseOtherMessageMedia } from "./messageMedia";

/** What a link in a message points to, shown over the page and loaded only now. */
export function MessageLinkPreview({
  preview,
  isDark,
  onClose,
}: {
  preview: Preview;
  isDark: boolean;
  onClose: () => void;
}) {
  const { t } = useTranslation("chat");
  const [actionsTarget, setActionsTarget] = useState<HTMLSpanElement | null>(null);
  const { kind, href, label, downloadHref } = preview;
  const [missingHref, setMissingHref] = useState("");
  const handleMissingChange = useCallback(
    (missing: boolean) => {
      setMissingHref((previous) => (missing ? href : previous === href ? "" : previous));
    },
    [href],
  );
  const missingOnDevice = Boolean(downloadHref && missingHref === href);
  // This site's files need the embedded cookie partition, which a new tab leaves.
  const openHref = downloadHref && readFrameProof(window.location) ? undefined : href;
  const failedText = t(openHref ? "linkPreviewFailed" : "documentPreviewFailed");
  return (
    <MediaLightbox
      open
      onClose={onClose}
      dialogLabel={t("documentPreviewDialog")}
      title={label}
      downloadHref={missingOnDevice ? undefined : downloadHref}
      downloadName={label}
      openHref={missingOnDevice ? undefined : openHref}
      image={kind === "image"}
      actionsRef={setActionsTarget}
    >
      {kind === "image" ? (
        <GraphicViewer src={href} alt={label} onBlankClick={onClose} />
      ) : kind === "video" || kind === "audio" ? (
        <WorkspaceMediaPreview
          src={href}
          name={label}
          audio={kind === "audio"}
          failedText={failedText}
          onPlay={pauseOtherMessageMedia}
        />
      ) : (
        <DocumentPreview
          kind={kind}
          href={href}
          title={label}
          isDark={isDark}
          failedText={failedText}
          missingText={downloadHref ? t("attachmentNotOnDevice") : undefined}
          onMissingChange={downloadHref ? handleMissingChange : undefined}
          actionsTarget={actionsTarget}
          toggleButtonClassName={dialogIconKey}
          toggleIconClassName="h-[18px] w-[18px]"
        />
      )}
    </MediaLightbox>
  );
}
