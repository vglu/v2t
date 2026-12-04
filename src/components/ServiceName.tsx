import type { ServiceLabel } from "../lib/addInput";

/** The known name in large, the real host beside it; an unknown service by its host. */
export function ServiceName({ service }: { service: ServiceLabel }) {
  return (
    <>
      <strong className="service-name">{service.name}</strong>
      {service.host ? (
        <>
          {" "}
          <span className="service-host" title={service.host}>
            ({service.host})
          </span>
        </>
      ) : null}
    </>
  );
}
