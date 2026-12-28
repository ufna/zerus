import { For, Show } from "solid-js";
import type { BoardWorkflow } from "../../extensions/packages";
import { tr } from "../../i18n";
import "../styles/board-workflow.css";

// Show the same rules during package review and before creating a task.
export function BoardWorkflowPreview(props: { workflow: BoardWorkflow }) {
  return <section class="xb-workflow">
    <header>
      <b>{tr("Workflow for new tasks")}</b>
      <span>{props.workflow.maxRounds === 1 ? tr("One round") : tr("Up to %n rounds", props.workflow.maxRounds)}</span>
    </header>
    <ol>
      <For each={props.workflow.stages}>{(stage, index) =>
        <li>
          <bdi dir="ltr">{index() + 1}. {stage.id}</bdi>
          <Show when={props.workflow.maxRounds > 1}>
            <span>{tr("Rework starts at %1", stage.onReturn)}</span>
          </Show>
        </li>
      }</For>
    </ol>
    <p>{tr("A return in the last round requires a lead to reassign the task.")}</p>
  </section>;
}
