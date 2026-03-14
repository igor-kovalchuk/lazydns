FROM mirror.gcr.io/library/alpine:3.21
RUN apk add --no-cache curl jq bash
COPY provision.sh /provision.sh
COPY run-tests.sh /run-tests.sh
RUN chmod +x /provision.sh /run-tests.sh
CMD ["/bin/bash", "-c", "/provision.sh && /run-tests.sh"]
