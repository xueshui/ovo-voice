package turnserver

import (
	"errors"
	"fmt"
	"log/slog"
	"net"
	"strconv"
	"sync"

	"github.com/pion/turn/v4"
)

// portRangeRelay 只在指定端口范围内分配 TURN 中继 UDP 端口，
// 便于安全组按固定范围放行；范围内无空闲端口时返回明确错误。
type portRangeRelay struct {
	relayIP net.IP
	anyAddr string
	minPort uint16
	maxPort uint16

	mu   sync.Mutex
	next uint32
}

func newPortRangeRelay(relayIP net.IP, anyAddr string, minPort, maxPort uint16) *portRangeRelay {
	return &portRangeRelay{relayIP: relayIP, anyAddr: anyAddr, minPort: minPort, maxPort: maxPort}
}

// Validate 由 pion/turn 在启动时调用。
func (r *portRangeRelay) Validate() error {
	if r.relayIP == nil {
		return errors.New("TURN 中继地址为空")
	}
	if r.minPort == 0 || r.maxPort == 0 || r.minPort > r.maxPort {
		return fmt.Errorf("TURN 中继端口范围非法: %d-%d", r.minPort, r.maxPort)
	}
	return nil
}

func (r *portRangeRelay) AllocatePacketConn(network string, requestedPort int) (net.PacketConn, net.Addr, error) {
	if requestedPort != 0 {
		if requestedPort < int(r.minPort) || requestedPort > int(r.maxPort) {
			return nil, nil, fmt.Errorf("TURN 请求的中继端口 %d 不在允许范围 %d-%d",
				requestedPort, r.minPort, r.maxPort)
		}
		return r.listen(network, uint16(requestedPort))
	}

	total := int(r.maxPort-r.minPort) + 1
	r.mu.Lock()
	start := int(r.next % uint32(total))
	r.next++
	r.mu.Unlock()

	// 从轮转起点顺序扫描范围内端口，退避到下一个，避免随机重试导致的误判。
	for offset := 0; offset < total; offset++ {
		port := r.minPort + uint16((start+offset)%total)
		conn, addr, err := r.listen(network, port)
		if err == nil {
			return conn, addr, nil
		}
	}

	slog.Error("TURN 中继端口范围已耗尽", "min", r.minPort, "max", r.maxPort, "network", network)
	return nil, nil, fmt.Errorf("TURN 中继端口范围 %d-%d 已耗尽，请扩大 turn.relayPortRange 或释放空闲频道",
		r.minPort, r.maxPort)
}

func (r *portRangeRelay) listen(network string, port uint16) (net.PacketConn, net.Addr, error) {
	conn, err := net.ListenPacket(network, net.JoinHostPort(r.anyAddr, strconv.Itoa(int(port))))
	if err != nil {
		return nil, nil, err
	}
	addr, ok := conn.LocalAddr().(*net.UDPAddr)
	if !ok {
		_ = conn.Close()
		return nil, nil, errors.New("TURN 中继监听地址类型异常")
	}
	addr.IP = r.relayIP
	return conn, addr, nil
}

func (r *portRangeRelay) AllocateConn(string, int) (net.Conn, net.Addr, error) {
	return nil, nil, errors.New("TURN TCP 中继暂不支持")
}

// relayGenerator 有端口范围时使用固定范围分配，否则沿用系统随机端口。
func relayGenerator(relayIP net.IP, anyAddr string, minPort, maxPort int) turn.RelayAddressGenerator {
	if minPort > 0 && maxPort > 0 {
		return newPortRangeRelay(relayIP, anyAddr, uint16(minPort), uint16(maxPort))
	}
	return &turn.RelayAddressGeneratorStatic{RelayAddress: relayIP, Address: anyAddr}
}
