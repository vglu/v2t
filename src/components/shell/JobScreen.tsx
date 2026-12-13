/** The screen of a job: what was added in one go (card 139). */
import type { ReactNode } from "react";
import { useTranslation } from "react-i18next";
import type { Job } from "../../lib/jobs";
import { recordTitle } from "../../lib/queueLifecycle/queue";

type Props = {
  job: Job;
  onOpen: (recordId: string) => void;
  /** What was said about the add that made this job. */
  notices?: ReactNode;
};

export function JobScreen({ job, onOpen, notices }: Props) {
  const { t } = useTranslation("shell");
  const title = job.title || t("job.files", { count: job.records.length });
  return (
    <section className="job-screen" data-testid="job-screen">
      <h2>{title}</h2>
      <p>{t("job.records", { count: job.records.length })}</p>
      {notices}
      <ul>
        {job.records.map((item) => (
          <li key={item.id}>
            <button type="button" onClick={() => onOpen(item.id)}>
              {recordTitle(item)}
            </button>
          </li>
        ))}
      </ul>
    </section>
  );
}
