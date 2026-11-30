import { workflow } from "sdk";
import { aside } from "workflows/steps";

export default workflow({
  schema_version: 1,
  name: "pergunta",
  aside: true,
  accepts: [],
  triggers: [],
  statuses: ["Conversando", "Feito"],
  steps: [aside({ agent: "aside", status: "Conversando", doneStatus: "Feito" })],
});
