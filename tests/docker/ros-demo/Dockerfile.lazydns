FROM scratch
COPY lazydns /lazydns
COPY config.yaml /etc/lazydns/config.yaml
ENTRYPOINT ["/lazydns", "start", "-d", "/etc/lazydns"]
