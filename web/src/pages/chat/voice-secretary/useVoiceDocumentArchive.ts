import { useCallback, useEffect, useState, type Dispatch, type SetStateAction } from "react";
import type { TFunction } from "i18next";
import { archiveVoiceAssistantDocument } from "../../../services/api";
import { deleteVoiceAssistantDocument } from "../../../services/api/voiceDocumentDelete";
import type { AssistantVoiceDocument } from "../../../types";
import { findVoiceDocument, voiceDocumentPath } from "./voiceComposerUtils";
import { sameVoiceDocumentSession, type VoiceDocumentDraftSnapshot } from "./documentDraftSession";
import {
  archiveVoiceDocumentWithReferenceCleanup,
  type ClearVoiceDocumentReferences,
} from "./voiceDocumentReferenceLifecycle";

type RefreshAssistant = (opts?: { quiet?: boolean }) => Promise<void>;
export type VoiceSecretaryAction =
  | ""
  | "enable"
  | "transcribe"
  | "save_doc"
  | "new_doc"
  | "instruct_doc"
  | "instruct_ask"
  | "archive_doc"
  | "clear_ask";

export type PendingVoiceDocumentAction = {
  groupId: string;
  documentPath: string;
  title: string;
  remove: boolean;
  description: string;
  warning?: string;
  isActiveTarget: boolean;
  initialDraft: VoiceDocumentDraftSnapshot;
  fallbackDocument: AssistantVoiceDocument;
};

export function useVoiceDocumentArchive({
  selectedGroupId,
  activeDocumentWritePath,
  viewedDocumentPath,
  documents,
  archivedDocumentPathsRef,
  captureTargetDocumentPathRef,
  isCurrentGroup,
  getDraftSnapshot,
  preserveUnavailableDraft,
  loadDocumentDraft,
  clearReferences,
  refreshAssistant,
  setActionBusy,
  setDocuments,
  setViewedDocumentPath,
  setDocumentEditing,
  setCaptureTargetDocumentPath,
  showError,
  showNotice,
  t,
}: {
  selectedGroupId: string;
  activeDocumentWritePath: string;
  viewedDocumentPath: string;
  documents: AssistantVoiceDocument[];
  archivedDocumentPathsRef: { current: Set<string> };
  captureTargetDocumentPathRef: { current: string };
  isCurrentGroup: (groupId: string) => boolean;
  getDraftSnapshot: () => VoiceDocumentDraftSnapshot;
  preserveUnavailableDraft: (document: AssistantVoiceDocument, path: string) => void;
  loadDocumentDraft: (document: AssistantVoiceDocument | null) => void;
  clearReferences: ClearVoiceDocumentReferences;
  refreshAssistant: RefreshAssistant;
  setActionBusy: Dispatch<SetStateAction<VoiceSecretaryAction>>;
  setDocuments: Dispatch<SetStateAction<AssistantVoiceDocument[]>>;
  setViewedDocumentPath: Dispatch<SetStateAction<string>>;
  setDocumentEditing: Dispatch<SetStateAction<boolean>>;
  setCaptureTargetDocumentPath: Dispatch<SetStateAction<string>>;
  showError: (message: string) => void;
  showNotice: (notice: { message: string }) => void;
  t: TFunction;
}) {
  const [pendingAction, setPendingAction] = useState<PendingVoiceDocumentAction | null>(null);

  // 切换工作组时立即清空待确认状态，避免跨组误删或误归档。
  useEffect(() => {
    setPendingAction(null);
  }, [selectedGroupId]);

  const requestAction = useCallback(
    (targetDocument?: AssistantVoiceDocument | null, remove = false) => {
      const groupId = String(selectedGroupId || "").trim();
      const documentPath = targetDocument
        ? voiceDocumentPath(targetDocument)
        : activeDocumentWritePath || viewedDocumentPath;
      if (!groupId || !documentPath) return;
      const archivedDocument = targetDocument || findVoiceDocument(documents, documentPath);
      const title = String(archivedDocument?.title || documentPath).trim();
      const isActiveTarget = documentPath === (activeDocumentWritePath || viewedDocumentPath);
      const initialDraft = getDraftSnapshot();
      const warning =
        isActiveTarget && initialDraft.dirty
          ? t("voiceSecretaryArchiveDiscardEdits", {
              defaultValue: "Unsaved edits in this panel will also be discarded.",
            })
          : undefined;
      const description = t(
        remove ? "voiceSecretaryDeleteDocumentConfirm" : "voiceSecretaryArchiveDocumentConfirm",
        {
          title,
          defaultValue: remove
            ? 'Delete document "{{title}}"? Its file will be deleted and cannot be recovered.'
            : 'Archive document "{{title}}"?',
        },
      );
      const fallbackDocument = archivedDocument || {
        document_id: "",
        document_path: documentPath,
        title,
        status: "archived",
      };
      setPendingAction({
        groupId,
        documentPath,
        title,
        remove,
        description,
        warning,
        isActiveTarget,
        initialDraft,
        fallbackDocument,
      });
    },
    [activeDocumentWritePath, documents, getDraftSnapshot, selectedGroupId, t, viewedDocumentPath],
  );

  const cancelPendingAction = useCallback(() => {
    setPendingAction(null);
  }, []);

  const confirmPendingAction = useCallback(async () => {
    if (!pendingAction) return;
    const { groupId, documentPath, remove, isActiveTarget, initialDraft, fallbackDocument } =
      pendingAction;
    if (!isCurrentGroup(groupId)) {
      setPendingAction(null);
      return;
    }
    setActionBusy("archive_doc");
    try {
      const response = await archiveVoiceDocumentWithReferenceCleanup({
        groupId,
        documentPath,
        fallbackDocument,
        clearReferences,
        archiveDocument: remove ? deleteVoiceAssistantDocument : archiveVoiceAssistantDocument,
      });
      if (!isCurrentGroup(groupId)) return;
      if (!response.ok) {
        showError(response.error.message);
        return;
      }
      archivedDocumentPathsRef.current.add(documentPath);
      setDocuments((current) =>
        current.filter((document) => voiceDocumentPath(document) !== documentPath),
      );
      if (isActiveTarget) {
        const current = getDraftSnapshot();
        if (sameVoiceDocumentSession(current, initialDraft) && current.path === documentPath) {
          if (current.content !== initialDraft.content) {
            preserveUnavailableDraft(fallbackDocument, documentPath);
          } else {
            setViewedDocumentPath("");
            loadDocumentDraft(null);
            setDocumentEditing(false);
          }
        }
      }
      if (captureTargetDocumentPathRef.current === documentPath) {
        captureTargetDocumentPathRef.current = "";
        setCaptureTargetDocumentPath("");
      }
      showNotice({
        message: t(remove ? "voiceSecretaryDocumentDeleted" : "voiceSecretaryDocumentArchived", {
          defaultValue: remove ? "Document deleted." : "Voice Secretary working document archived.",
        }),
      });
      await refreshAssistant({ quiet: true });
    } catch {
      if (!isCurrentGroup(groupId)) return;
      showError(
        t(remove ? "voiceSecretaryDocumentDeleteFailed" : "voiceSecretaryDocumentArchiveFailed", {
          defaultValue: remove
            ? "Failed to delete the Voice Secretary document."
            : "Failed to archive the Voice Secretary document.",
        }),
      );
    } finally {
      setPendingAction(null);
      if (isCurrentGroup(groupId)) setActionBusy("");
    }
  }, [
    archivedDocumentPathsRef,
    captureTargetDocumentPathRef,
    clearReferences,
    getDraftSnapshot,
    isCurrentGroup,
    loadDocumentDraft,
    pendingAction,
    preserveUnavailableDraft,
    refreshAssistant,
    setActionBusy,
    setCaptureTargetDocumentPath,
    setDocumentEditing,
    setDocuments,
    setViewedDocumentPath,
    showError,
    showNotice,
    t,
  ]);

  return { requestAction, pendingAction, confirmPendingAction, cancelPendingAction };
}
